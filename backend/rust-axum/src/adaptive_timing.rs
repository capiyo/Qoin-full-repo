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
pub struct TimingPredictionDraft {
    pub schema_version: u32,
    pub prediction_id: String,
    pub edge_id: String,
    pub pattern_key: String,
    pub relationship_fingerprint: String,
    pub model_version: String,
    pub mechanics_score: f64,
    #[serde(default)]
    pub decision_bar: u64,
    pub decision_ts_ms: i64,
    pub label_due_at_ms: i64,
    pub reference_price: f64,
    pub pass_id: u8,
    pub independence_key: String,
    pub direction: i8,
    pub baseline_direction: i8,
    pub expected_move_bps: f64,
    pub transaction_cost_bps: f64,
    pub transaction_cost_verified: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TimingPrediction {
    pub prediction_id: String,
    #[serde(default)]
    pub edge_id: String,
    pub pattern_key: String,
    #[serde(default)]
    pub relationship_fingerprint: String,
    pub model_version: String,
    #[serde(default)]
    pub mechanics_score: f64,
    pub decision_bar: u64,
    #[serde(default)]
    pub decision_ts_ms: i64,
    #[serde(default)]
    pub label_due_at_ms: i64,
    #[serde(default)]
    pub reference_price: f64,
    pub pass_id: u8,
    pub independence_key: String,
    pub direction: i8,
    pub baseline_direction: i8,
    pub expected_move_bps: f64,
    pub transaction_cost_bps: f64,
    #[serde(default)]
    pub transaction_cost_verified: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TimingOutcome {
    pub prediction_id: String,
    #[serde(default)]
    pub edge_id: String,
    pub pattern_key: String,
    pub model_version: String,
    #[serde(default)]
    pub mechanics_score: f64,
    #[serde(default)]
    pub direction: i8,
    pub decision_bar: u64,
    pub outcome_bar: u64,
    #[serde(default)]
    pub decision_ts_ms: i64,
    #[serde(default)]
    pub label_due_at_ms: i64,
    pub pass_id: u8,
    pub independence_key: String,
    #[serde(default)]
    pub expected_move_bps: f64,
    #[serde(default)]
    pub transaction_cost_bps: f64,
    #[serde(default)]
    pub transaction_cost_verified: bool,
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
    #[serde(default)]
    pub verified_sample_count: u32,
    #[serde(default)]
    pub recent_verified_sample_keys: BTreeSet<String>,
    #[serde(default)]
    pub recent_verified_passes: BTreeMap<String, u8>,
    #[serde(default)]
    pub recent_sample_keys: VecDeque<(String, f64, f64)>,
    pub validation_passes: BTreeSet<u8>,
    pub net_expectancy_sum_bps: f64,
    pub momentum_expectancy_sum_bps: f64,
    #[serde(default)]
    pub negative_cusum_bps: f64,
    #[serde(default)]
    pub faded: bool,
}

impl PatternEvidence {
    pub fn independent_samples(&self) -> usize {
        self.independent_sample_keys.len()
    }

    pub fn net_expectancy_bps(&self) -> Option<f64> {
        let count = self.verified_sample_count as usize;
        (count > 0).then_some(self.net_expectancy_sum_bps / count as f64)
    }

    pub fn momentum_expectancy_bps(&self) -> Option<f64> {
        let count = self.verified_sample_count as usize;
        (count > 0).then_some(self.momentum_expectancy_sum_bps / count as f64)
    }

    pub fn validated(&self) -> bool {
        !self.faded
            && self.verified_sample_count as usize >= MAX_RETAINED_OUTCOMES
            && self.validation_passes.len() >= 3
            && self.net_expectancy_bps().is_some_and(|value| value > 0.0)
            && self.net_expectancy_bps().zip(self.momentum_expectancy_bps())
                .is_some_and(|(net, baseline)| net > baseline)
    }

    /// Empirical out-of-sample evidence score from net-edge improvement over
    /// the momentum baseline, scaled by observed sample dispersion.
    pub fn confidence_score(&self) -> Option<f64> {
        if !self.validated() || (self.verified_sample_count as usize) < MAX_RETAINED_OUTCOMES {
            return None;
        }
        let differences = self.recent_sample_keys.iter()
            .filter(|(key, _, _)| self.recent_verified_sample_keys.contains(key))
            .map(|(_, net, baseline)| *net - *baseline)
            .collect::<Vec<_>>();
        if differences.iter().any(|value| !value.is_finite()) {
            return None;
        }
        let count = differences.len() as f64;
        let mean = differences.iter().sum::<f64>() / count;
        let variance = differences.iter().map(|value| (*value - mean).powi(2)).sum::<f64>()
            / (count - 1.0).max(1.0);
        let standard_error = (variance / count).sqrt();
        if !mean.is_finite() || !standard_error.is_finite() || mean <= 0.0 {
            return None;
        }
        let signal_to_noise = if standard_error <= f64::EPSILON { 8.0 }
            else { (mean / standard_error).clamp(0.0, 8.0) };
        Some((0.5 + 0.49 * signal_to_noise / (1.0 + signal_to_noise)).clamp(0.5, 0.99))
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
pub struct AdaptiveTimingState {
    pub scope: InstrumentEngineScope,
    pub activity_unit: ActivityUnit,
    pub lifecycle: LearningLifecycle,
    pub last_bar_sequence: u64,
    /// Provider event time of the last completed activity bar; prevents a
    /// higher sequence from carrying an earlier close timestamp.
    #[serde(default)]
    pub last_bar_closed_at_ms: i64,
    #[serde(default)]
    pub last_bar_close_price: Option<f64>,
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
            last_bar_closed_at_ms: 0,
            last_bar_close_price: None,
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

    /// Version-one worker checkpoints never persisted causally anchored
    /// Mechanics predictions. Reset the timing learner during the v2 migration
    /// rather than treating legacy pattern aggregates as directional evidence.
    pub fn reset_learning_state(&mut self) {
        self.lifecycle = LearningLifecycle::Learning;
        self.last_bar_sequence = 0;
        self.last_bar_closed_at_ms = 0;
        self.last_bar_close_price = None;
        self.last_prediction_bar = 0;
        self.last_pattern_key = None;
        self.pattern_persistence_bars = 0;
        self.pending_predictions.clear();
        self.outcomes.clear();
        self.patterns.clear();
        self.memory_candidates = MEMORY_HALF_LIVES_BARS.iter().map(|half_life| MemoryCandidate {
            half_life_bars: *half_life,
            mean_squared_error: None,
            observations: 0,
        }).collect();
        self.selected_half_life_bars = 200;
        self.negative_cusum_bps = 0.0;
    }

    /// Advance on a completed volume bar or forex tick-count bar. Raw ticks are
    /// intentionally not accepted or retained by this state object.
    pub fn observe_activity_bar(&mut self, bar: &ActivityBar) -> Result<(), &'static str> {
        bar.validate(self.activity_unit, self.last_bar_sequence)?;
        // Multiple distinct provider events can share a millisecond. The
        // event cursor deduplicates IDs; this state rejects only time regression.
        if bar.closed_at_ms < self.last_bar_closed_at_ms {
            return Err("activity bar close time cannot move backwards");
        }
        self.last_bar_sequence = bar.sequence;
        self.last_bar_closed_at_ms = bar.closed_at_ms;
        self.last_bar_close_price = Some(bar.close_price);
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
            || prediction.decision_ts_ms != self.last_bar_closed_at_ms
            || prediction.label_due_at_ms <= prediction.decision_ts_ms
            || !prediction.reference_price.is_finite() || prediction.reference_price <= 0.0
            || prediction.edge_id.trim().is_empty()
            || prediction.relationship_fingerprint.trim().is_empty()
            || prediction.pass_id > 2
            || !matches!(prediction.direction, -1 | 1)
            || !matches!(prediction.baseline_direction, -1 | 0 | 1)
            || !prediction.mechanics_score.is_finite()
            || !prediction.expected_move_bps.is_finite() || prediction.expected_move_bps <= 0.0
            || !prediction.transaction_cost_bps.is_finite() || prediction.transaction_cost_bps < 0.0
            || self.pending_predictions.iter().any(|item| {
                item.prediction_id == prediction.prediction_id
                    || item.label_due_at_ms > prediction.decision_ts_ms
            })
            || self.outcomes.iter().any(|item| {
                item.prediction_id == prediction.prediction_id
                    || item.label_due_at_ms > prediction.decision_ts_ms
            })
            || self.pending_predictions.len() >= MAX_PENDING_PREDICTIONS
        {
            return Err("prediction is invalid, duplicated, stale or outside the bounded queue");
        }
        let directional_pattern_key = format!(
            "{}::{}::{}::{}", prediction.pattern_key, prediction.direction, prediction.model_version, prediction.edge_id
        );
        if !self.patterns.contains_key(&directional_pattern_key) && self.patterns.len() >= MAX_PATTERNS {
            return Err("timing pattern capacity is exhausted");
        }
        if self.last_pattern_key.as_deref() == Some(directional_pattern_key.as_str())
            && prediction.decision_bar == self.last_prediction_bar.saturating_add(1)
        {
            self.pattern_persistence_bars = self.pattern_persistence_bars.saturating_add(1);
        } else {
            self.last_pattern_key = Some(directional_pattern_key);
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
        let net_edge_advantage_bps = net_edge_bps - baseline_net_bps;
        let outcome = TimingOutcome {
            prediction_id: prediction.prediction_id,
            edge_id: prediction.edge_id.clone(),
            pattern_key: prediction.pattern_key.clone(),
            model_version: prediction.model_version.clone(),
            mechanics_score: prediction.mechanics_score,
            direction: prediction.direction,
            decision_bar: prediction.decision_bar,
            outcome_bar,
            decision_ts_ms: prediction.decision_ts_ms,
            label_due_at_ms: prediction.label_due_at_ms,
            pass_id: prediction.pass_id,
            independence_key: prediction.independence_key.clone(),
            expected_move_bps: prediction.expected_move_bps,
            transaction_cost_bps: prediction.transaction_cost_bps,
            transaction_cost_verified: prediction.transaction_cost_verified,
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

        // CUSUM tracks adverse net-edge drift on independent matured evidence.
        let directional_pattern_key = format!(
            "{}::{}::{}::{}", prediction.pattern_key, prediction.direction, prediction.model_version, prediction.edge_id
        );
        let (pattern_faded, pattern_validated, pattern_has_samples) = {
            let evidence = self.patterns.entry(directional_pattern_key).or_default();
            if !evidence.independent_sample_keys.contains(&prediction.independence_key) {
                evidence.independent_sample_keys.insert(prediction.independence_key.clone());
                evidence.recent_sample_keys.push_back((
                    prediction.independence_key.clone(),
                    outcome.net_edge_bps,
                    outcome.momentum_baseline_net_bps,
                ));
                if outcome.transaction_cost_verified {
                    self.negative_cusum_bps = (self.negative_cusum_bps
                        + (-net_edge_advantage_bps - config.cusum_drift_bps)).max(0.0);
                    evidence.negative_cusum_bps = (evidence.negative_cusum_bps
                        + (-net_edge_advantage_bps - config.cusum_drift_bps)).max(0.0);
                    if evidence.negative_cusum_bps >= config.cusum_threshold_bps {
                        evidence.faded = true;
                    }
                    evidence.verified_sample_count = evidence.verified_sample_count.saturating_add(1);
                    evidence.recent_verified_sample_keys.insert(prediction.independence_key.clone());
                    evidence.recent_verified_passes.insert(
                        prediction.independence_key.clone(), outcome.pass_id,
                    );
                    evidence.validation_passes.insert(outcome.pass_id);
                    evidence.net_expectancy_sum_bps += outcome.net_edge_bps;
                    evidence.momentum_expectancy_sum_bps += outcome.momentum_baseline_net_bps;
                }
                if evidence.recent_sample_keys.len() > MAX_RETAINED_OUTCOMES {
                    if let Some((expired, old_net, old_baseline)) =
                        evidence.recent_sample_keys.pop_front()
                    {
                        evidence.independent_sample_keys.remove(&expired);
                        if evidence.recent_verified_sample_keys.remove(&expired) {
                            evidence.verified_sample_count = evidence.verified_sample_count.saturating_sub(1);
                            evidence.net_expectancy_sum_bps -= old_net;
                            evidence.momentum_expectancy_sum_bps -= old_baseline;
                            evidence.recent_verified_passes.remove(&expired);
                        }
                    }
                }
                evidence.validation_passes = evidence.recent_verified_passes.values()
                    .copied().collect();
            }
            (evidence.faded, evidence.validated(), evidence.verified_sample_count > 0)
        };
        if self.outcomes.len() == MAX_RETAINED_OUTCOMES {
            self.outcomes.pop_front();
        }
        self.outcomes.push_back(outcome.clone());
        self.lifecycle = if pattern_faded {
            LearningLifecycle::Faded
        } else if pattern_validated {
            LearningLifecycle::Validated
        } else if pattern_has_samples {
            LearningLifecycle::Candidate
        } else {
            LearningLifecycle::Learning
        };
        Ok(outcome)
    }

    /// Entry gate derived exclusively from this worker's validated timing
    /// outcomes and current activity watermark. No caller-supplied score is trusted.
    pub fn entry_eligible_for_pattern(
        &self,
        pattern_key: &str,
        model_version: &str,
        edge_id: &str,
        direction: i8,
        now_ms: i64,
        max_age_ms: i64,
        broker_price_stop_confirmed: bool,
        config: &AdaptiveTimingConfig,
    ) -> bool {
        if !matches!(direction, -1 | 1) || now_ms <= 0 || max_age_ms <= 0
            || self.last_bar_closed_at_ms <= 0
            || self.last_bar_closed_at_ms > now_ms
            || now_ms.saturating_sub(self.last_bar_closed_at_ms) > max_age_ms
        {
            return false;
        }
        let directional_pattern_key = format!("{pattern_key}::{direction}::{model_version}::{edge_id}");
        let Some(pattern) = self.patterns.get(&directional_pattern_key) else { return false; };
        let Some(score) = pattern.confidence_score() else { return false; };
        let Some(latest) = self.outcomes.iter().rev()
            .find(|outcome| outcome.pattern_key == pattern_key
                && outcome.direction == direction
                && outcome.model_version == model_version
                && outcome.edge_id == edge_id)
            else { return false; };
        if latest.edge_id.trim().is_empty()
            || latest.model_version != model_version
            || latest.edge_id != edge_id
            || latest.label_due_at_ms <= 0 || latest.label_due_at_ms > now_ms
            || !latest.net_edge_bps.is_finite() || latest.net_edge_bps <= 0.0
            || latest.net_edge_bps <= latest.momentum_baseline_net_bps
            || !latest.expected_move_bps.is_finite() || latest.expected_move_bps <= 0.0
            || !latest.transaction_cost_bps.is_finite() || latest.transaction_cost_bps < 0.0
            || !latest.transaction_cost_verified
        {
            return false;
        }
        self.entry_eligible(
            &directional_pattern_key, score, latest.expected_move_bps,
            latest.transaction_cost_bps, true, broker_price_stop_confirmed, config,
        )
    }

    /// Mature due predictions only after a later provider-derived activity bar
    /// has actually been observed at or beyond each prediction's label horizon.
    pub fn score_due_predictions(
        &mut self,
        outcome_at_ms: i64,
        outcome_price: f64,
        config: &AdaptiveTimingConfig,
    ) -> Result<Vec<TimingOutcome>, &'static str> {
        config.validate()?;
        if outcome_at_ms <= 0 || !outcome_price.is_finite() || outcome_price <= 0.0 {
            return Err("timing outcome observation is invalid");
        }
        // Legacy checkpoints may contain predictions written before causal
        // reference-price and label-horizon fields existed. Discard those
        // incomplete pending records deterministically; never score them.
        self.pending_predictions.retain(|prediction|
            prediction.decision_ts_ms > 0
                && prediction.label_due_at_ms > prediction.decision_ts_ms
                && prediction.reference_price.is_finite()
                && prediction.reference_price > 0.0
                && !prediction.edge_id.trim().is_empty()
                && !prediction.relationship_fingerprint.trim().is_empty()
        );
        let due = self.pending_predictions.iter()
            .filter(|prediction| prediction.label_due_at_ms <= outcome_at_ms)
            .cloned().collect::<Vec<_>>();
        // Validate the entire due batch before mutating any prediction state.
        let mut realized = Vec::with_capacity(due.len());
        for prediction in &due {
            if outcome_at_ms <= prediction.decision_ts_ms
                || self.last_bar_sequence <= prediction.decision_bar
                || !prediction.reference_price.is_finite()
                || prediction.reference_price <= 0.0
            {
                return Err("timing outcome is not a later, causally available observation");
            }
            let move_bps = (outcome_price / prediction.reference_price - 1.0) * 10_000.0;
            if !move_bps.is_finite() {
                return Err("timing outcome return calculation overflowed");
            }
            realized.push((prediction.prediction_id.clone(), move_bps));
        }
        let mut outcomes = Vec::with_capacity(realized.len());
        let outcome_bar = self.last_bar_sequence;
        for (prediction_id, move_bps) in realized {
            outcomes.push(self.score_outcome(
                &prediction_id, outcome_bar, move_bps, config,
            )?);
        }
        Ok(outcomes)
    }

    pub fn entry_eligible(
        &self,
        pattern_key: &str,
        score: f64,
        expected_move_bps: f64,
        estimated_cost_bps: f64,
        signal_is_fresh: bool,
        broker_price_stop_confirmed: bool,
        config: &AdaptiveTimingConfig,
    ) -> bool {
        config.validate().is_ok()
            && self.patterns.get(pattern_key).is_some_and(PatternEvidence::validated)
            && self.last_pattern_key.as_deref() == Some(pattern_key)
            && self.pattern_persistence_bars >= config.minimum_persistence_bars
            && score.is_finite() && score >= config.entry_threshold
            && expected_move_bps.is_finite() && estimated_cost_bps.is_finite()
            && expected_move_bps > estimated_cost_bps && estimated_cost_bps >= 0.0
            && signal_is_fresh && broker_price_stop_confirmed
    }

    /// Evaluate an open position against the exact edge that opened it.
    /// Missing, stale, invalid, unverified or faded evidence is risk-reducing:
    /// it requests an exit rather than allowing an old score to keep exposure open.
    pub fn should_exit_for_pattern(
        &self,
        pattern_key: &str,
        model_version: &str,
        edge_id: &str,
        direction: i8,
        now_ms: i64,
        max_age_ms: i64,
        config: &AdaptiveTimingConfig,
    ) -> bool {
        if config.validate().is_err() || !matches!(direction, -1 | 1)
            || pattern_key.trim().is_empty() || model_version.trim().is_empty()
            || edge_id.trim().is_empty() || now_ms <= 0 || max_age_ms <= 0
            || self.last_bar_closed_at_ms <= 0
            || self.last_bar_closed_at_ms > now_ms
            || now_ms.saturating_sub(self.last_bar_closed_at_ms) > max_age_ms
        {
            return true;
        }
        let key = format!("{pattern_key}::{direction}::{model_version}::{edge_id}");
        let Some(pattern) = self.patterns.get(&key) else { return true; };
        if pattern.faded { return true; }
        let Some(score) = pattern.confidence_score() else { return true; };
        let Some(latest) = self.outcomes.iter().rev().find(|outcome|
            outcome.pattern_key == pattern_key
                && outcome.model_version == model_version
                && outcome.edge_id == edge_id
                && outcome.direction == direction
        ) else { return true; };
        latest.label_due_at_ms <= 0
            || latest.label_due_at_ms > now_ms
            || !latest.transaction_cost_verified
            || !latest.net_edge_bps.is_finite()
            || !latest.momentum_baseline_net_bps.is_finite()
            || latest.net_edge_bps <= 0.0
            || latest.net_edge_bps <= latest.momentum_baseline_net_bps
            || !score.is_finite()
            || score <= config.exit_threshold
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OpenTradeTiming {
    /// Provider position identity, not a client-generated order identifier.
    pub trade_id: String,
    #[serde(default)]
    pub opening_pattern_key: String,
    #[serde(default)]
    pub opening_edge_id: String,
    #[serde(default)]
    pub opening_model_version: String,
    pub direction: i8,
    pub protective_stop_price: f64,
}

impl OpenTradeTiming {
    pub fn tighten_stop(&mut self, proposed_stop: f64) -> bool {
        if !proposed_stop.is_finite() || proposed_stop <= 0.0
            || !self.protective_stop_price.is_finite() || self.protective_stop_price <= 0.0 {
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
            edge_id: "edge-a".into(),
            pattern_key: "pattern-a".into(),
            relationship_fingerprint: "relationship-a".into(),
            model_version: "mechanics-v1".into(),
            mechanics_score: 0.72,
            decision_bar: bar,
            decision_ts_ms: bar as i64 * 1_000,
            label_due_at_ms: bar as i64 * 1_000 + 1_000,
            reference_price: 1.0,
            pass_id: pass,
            independence_key: independence.into(),
            direction: 1,
            baseline_direction: 0,
            expected_move_bps: 8.0,
            transaction_cost_bps: 1.0,
            transaction_cost_verified: true,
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
    fn activity_bar_sequence_also_requires_monotonic_close_time() {
        let mut state = AdaptiveTimingState::new(
            scope("EURUSD"), ActivityUnit::Ticks,
        ).unwrap();
        state.observe_activity_bar(&ActivityBar {
            sequence: 1, closed_at_ms: 2_000, unit: ActivityUnit::Ticks,
            activity: 10.0, close_price: 1.1,
        }).unwrap();
        assert!(state.observe_activity_bar(&ActivityBar {
            sequence: 2, closed_at_ms: 1_999, unit: ActivityUnit::Ticks,
            activity: 11.0, close_price: 1.2,
        }).is_err());
        assert_eq!(state.last_bar_sequence, 1);
        assert_eq!(state.last_bar_closed_at_ms, 2_000);
    }

    #[test]
    fn distinct_provider_events_may_share_a_timestamp() {
        let mut state = AdaptiveTimingState::new(scope("EURUSD"), ActivityUnit::Ticks).unwrap();
        for sequence in 1..=2 {
            state.observe_activity_bar(&ActivityBar {
                sequence, closed_at_ms: 2_000, unit: ActivityUnit::Ticks,
                activity: 1.0, close_price: 1.1 + sequence as f64 / 10_000.0,
            }).unwrap();
        }
        assert_eq!(state.last_bar_sequence, 2);
        assert_eq!(state.last_bar_closed_at_ms, 2_000);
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
    fn due_prediction_waits_for_a_later_activity_bar_at_the_label_horizon() {
        let mut state = AdaptiveTimingState::new(scope("EURUSD"), ActivityUnit::Ticks).unwrap();
        complete_bar(&mut state, 1, ActivityUnit::Ticks);
        state.record_prediction(prediction("due-p1", 1, 0, "due-sample")).unwrap();

        // A timestamp before the label horizon cannot mature the prediction.
        assert!(state.score_due_predictions(1_500, 1.001, &config()).unwrap().is_empty());
        assert_eq!(state.pending_predictions.len(), 1);

        // The later provider bar is observed at the exact label horizon.
        complete_bar(&mut state, 2, ActivityUnit::Ticks);
        let outcomes = state.score_due_predictions(2_000, 1.001, &config()).unwrap();
        assert_eq!(outcomes.len(), 1);
        assert_eq!(outcomes[0].outcome_bar, 2);
        assert!((outcomes[0].realized_move_bps - 10.0).abs() < 1e-9);
        assert!((outcomes[0].net_edge_bps - 9.0).abs() < 1e-9);
        assert!(state.pending_predictions.is_empty());
    }

    #[test]
    fn legacy_predictions_without_causal_reference_are_never_scored() {
        let mut state = AdaptiveTimingState::new(scope("EURUSD"), ActivityUnit::Ticks).unwrap();
        complete_bar(&mut state, 1, ActivityUnit::Ticks);
        let mut legacy = prediction("legacy-p1", 1, 0, "legacy-sample");
        legacy.edge_id.clear();
        legacy.relationship_fingerprint.clear();
        legacy.label_due_at_ms = 0;
        legacy.reference_price = 0.0;
        state.last_prediction_bar = 1;
        state.pending_predictions.push(legacy);
        complete_bar(&mut state, 2, ActivityUnit::Ticks);
        assert!(state.score_due_predictions(2_000, 1.001, &config()).unwrap().is_empty());
        assert!(state.pending_predictions.is_empty());
        assert!(state.outcomes.is_empty());
    }

    #[test]
    fn overlapping_label_horizons_are_rejected_for_the_same_mechanics_pattern() {
        let mut state = AdaptiveTimingState::new(scope("EURUSD"), ActivityUnit::Ticks).unwrap();
        complete_bar(&mut state, 1, ActivityUnit::Ticks);
        let mut first = prediction("long-horizon-1", 1, 0, "independent-1");
        first.label_due_at_ms = 5_000;
        state.record_prediction(first).unwrap();

        complete_bar(&mut state, 2, ActivityUnit::Ticks);
        let mut second = prediction("overlapping-2", 2, 0, "independent-2");
        second.pattern_key = "a-different-edge".into();
        assert!(state.record_prediction(second).is_err());
        assert_eq!(state.pending_predictions.len(), 1);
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
        assert_eq!(state.patterns["pattern-a::1::mechanics-v1::edge-a"].independent_samples(), 1);
    }

    #[test]
    fn spread_only_cost_samples_never_validate_or_authorize_timing_entries() {
        let mut state = AdaptiveTimingState::new(scope("EURUSD"), ActivityUnit::Ticks).unwrap();
        let config = config();
        for bar in 1..=30 {
            complete_bar(&mut state, bar, ActivityUnit::Ticks);
            if bar > 1 {
                state.score_outcome(
                    &format!("unverified-p{}", bar - 1), bar, 105.0, &config,
                ).unwrap();
            }
            let mut draft = prediction(
                &format!("unverified-p{bar}"), bar, ((bar - 1) % 3) as u8,
                &format!("unverified-sample-{bar}"),
            );
            draft.transaction_cost_verified = false;
            state.record_prediction(draft).unwrap();
        }
        complete_bar(&mut state, 31, ActivityUnit::Ticks);
        state.score_outcome("unverified-p30", 31, 105.0, &config).unwrap();

        let evidence = &state.patterns["pattern-a::1::mechanics-v1::edge-a"];
        assert_eq!(evidence.verified_sample_count, 0);
        assert!(evidence.validation_passes.is_empty());
        assert!(!evidence.validated());
        assert_eq!(state.lifecycle, LearningLifecycle::Learning);
        assert!(!state.entry_eligible_for_pattern(
            "pattern-a", "mechanics-v1", "edge-a", 1, 31_000, 1_000, true, &config,
        ));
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
        assert!(state.patterns["pattern-a::1::mechanics-v1::edge-a"].validated());
        assert_eq!(state.lifecycle, LearningLifecycle::Validated);
        assert!(state.entry_eligible("pattern-a::1::mechanics-v1::edge-a", 0.8, 12.0, 2.0, true, true, &config()));
    }

    #[test]
    fn directional_patterns_keep_validation_and_cusum_isolated() {
        let mut state = AdaptiveTimingState::new(scope("EURUSD"), ActivityUnit::Ticks).unwrap();
        for bar in 1..=30 {
            complete_bar(&mut state, bar, ActivityUnit::Ticks);
            if bar > 1 {
                state.score_outcome(&format!("buy-p{}", bar - 1), bar, 5.0, &config()).unwrap();
            }
            let mut buy = prediction(&format!("buy-p{bar}"), bar,
                ((bar - 1) % 3) as u8, &format!("buy-sample-{bar}"));
            buy.pattern_key = "shared-pattern".into();
            state.record_prediction(buy).unwrap();
        }
        complete_bar(&mut state, 31, ActivityUnit::Ticks);
        state.score_outcome("buy-p30", 31, 5.0, &config()).unwrap();
        assert!(state.patterns["shared-pattern::1::mechanics-v1::edge-a"].validated());

        let mut sell = prediction("sell-p31", 31, 0, "sell-sample-31");
        sell.pattern_key = "shared-pattern".into();
        sell.direction = -1;
        state.record_prediction(sell).unwrap();
        for bar in 32..=38 {
            complete_bar(&mut state, bar, ActivityUnit::Ticks);
            state.score_outcome(&format!("sell-p{}", bar - 1), bar, 5.0, &config()).unwrap();
            if bar < 38 {
                let mut next = prediction(&format!("sell-p{bar}"), bar,
                    ((bar - 31) % 3) as u8, &format!("sell-sample-{bar}"));
                next.pattern_key = "shared-pattern".into();
                next.direction = -1;
                state.record_prediction(next).unwrap();
            }
        }
        assert!(state.patterns["shared-pattern::1::mechanics-v1::edge-a"].validated());
        assert!(state.patterns["shared-pattern::-1::mechanics-v1::edge-a"].faded);
        assert!(!state.patterns["shared-pattern::-1::mechanics-v1::edge-a"].validated());
    }

    #[test]
    fn live_entry_eligibility_uses_validated_fresh_timing_evidence_and_stop_guarantee() {
        let mut state = AdaptiveTimingState::new(scope("EURUSD"), ActivityUnit::Ticks).unwrap();
        for bar in 1..=30 {
            complete_bar(&mut state, bar, ActivityUnit::Ticks);
            if bar > 1 {
                state.score_outcome(&format!("entry-p{}", bar - 1), bar, 5.0, &config()).unwrap();
            }
            state.record_prediction(prediction(&format!("entry-p{bar}"), bar, ((bar - 1) % 3) as u8,
                &format!("entry-sample-{bar}"))).unwrap();
        }
        complete_bar(&mut state, 31, ActivityUnit::Ticks);
        state.score_outcome("entry-p30", 31, 5.0, &config()).unwrap();
        assert!(state.entry_eligible_for_pattern("pattern-a", "mechanics-v1", "edge-a", 1, 31_000, 1_000, true, &config()));
        assert!(!state.entry_eligible_for_pattern("pattern-a", "mechanics-v1", "edge-a", -1, 31_000, 1_000, true, &config()));
        assert!(!state.entry_eligible_for_pattern("pattern-a", "other-model", "edge-a", 1, 31_000, 1_000, true, &config()));
        assert!(!state.entry_eligible_for_pattern("pattern-a", "mechanics-v1", "other-edge", 1, 31_000, 1_000, true, &config()));
        assert!(!state.entry_eligible_for_pattern("pattern-a", "mechanics-v1", "edge-a", 1, 33_000, 1_000, true, &config()));
        assert!(!state.entry_eligible_for_pattern("pattern-a", "mechanics-v1", "edge-a", 1, 31_000, 1_000, false, &config()));
    }

    #[test]
    fn cusum_fades_an_edge_after_cumulative_adverse_net_outcomes() {
        let mut state = AdaptiveTimingState::new(scope("EURUSD"), ActivityUnit::Ticks).unwrap();
        let mut cfg = config();
        cfg.cusum_threshold_bps = 5.0;
        cfg.cusum_drift_bps = 0.0;
        complete_bar(&mut state, 1, ActivityUnit::Ticks);
        state.record_prediction(prediction("loss-1", 1, 0, "loss-sample-1")).unwrap();
        complete_bar(&mut state, 2, ActivityUnit::Ticks);
        state.score_outcome("loss-1", 2, -2.0, &cfg).unwrap();
        state.record_prediction(prediction("loss-2", 2, 1, "loss-sample-2")).unwrap();
        complete_bar(&mut state, 3, ActivityUnit::Ticks);
        state.score_outcome("loss-2", 3, -3.0, &cfg).unwrap();
        assert_eq!(state.lifecycle, LearningLifecycle::Faded);
        assert!(state.should_exit_for_pattern("pattern-a", "mechanics-v1", "edge-a", 1, 3_000, 10_000, &cfg));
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
        assert!(state.should_exit_for_pattern("pattern-a", "mechanics-v1", "edge-a", 1, 10_000, 5_000, &config()));
        let heartbeat = TradeHeartbeat { trade_id: "trade-1".into(), last_heartbeat_at_ms: None, maximum_age_ms: 5_000 };
        assert_eq!(heartbeat.disposition(10_000), HeartbeatDisposition::BlockNewEntriesAndAlert);
        assert!(heartbeat.exits_remain_allowed());
    }

    #[test]
    fn live_exit_uses_exact_opening_edge_and_fails_closed_on_stale_or_missing_evidence() {
        let mut state = AdaptiveTimingState::new(scope("EURUSD"), ActivityUnit::Ticks).unwrap();
        assert!(state.should_exit_for_pattern(
            "pattern-a", "mechanics-v1", "edge-a", 1, 10_000, 5_000, &config(),
        ));
        for bar in 1..=30 {
            complete_bar(&mut state, bar, ActivityUnit::Ticks);
            if bar > 1 {
                state.score_outcome(&format!("exit-p{}", bar - 1), bar, 5.0, &config()).unwrap();
            }
            state.record_prediction(prediction(
                &format!("exit-p{bar}"), bar, ((bar - 1) % 3) as u8,
                &format!("exit-sample-{bar}"),
            )).unwrap();
        }
        complete_bar(&mut state, 31, ActivityUnit::Ticks);
        state.score_outcome("exit-p30", 31, 5.0, &config()).unwrap();
        assert!(!state.should_exit_for_pattern(
            "pattern-a", "mechanics-v1", "edge-a", 1, 31_000, 1_000, &config(),
        ));
        assert!(state.should_exit_for_pattern(
            "pattern-a", "wrong-model", "edge-a", 1, 31_000, 1_000, &config(),
        ));
        assert!(state.should_exit_for_pattern(
            "pattern-a", "mechanics-v1", "wrong-edge", 1, 31_000, 1_000, &config(),
        ));
        assert!(state.should_exit_for_pattern(
            "pattern-a", "mechanics-v1", "edge-a", 1, 33_000, 1_000, &config(),
        ));
    }

    #[test]
    fn invalid_existing_stop_is_never_replaced_by_a_tighten_request() {
        let mut trade = OpenTradeTiming {
            trade_id: "trade".into(),
            opening_pattern_key: "pattern".into(),
            opening_edge_id: "edge".into(),
            opening_model_version: "model-v1".into(),
            direction: 1,
            protective_stop_price: 0.0,
        };
        assert!(!trade.tighten_stop(1.0));
        assert_eq!(trade.protective_stop_price, 0.0);
    }

    #[test]
    fn open_trade_keeps_opening_model_and_stop_never_widens() {
        let mut trade = OpenTradeTiming {
            trade_id: "trade-1".into(),
            opening_pattern_key: "pattern-1".into(),
            opening_edge_id: "edge-1".into(),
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
