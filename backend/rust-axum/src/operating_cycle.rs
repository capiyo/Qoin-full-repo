use std::time::{SystemTime, UNIX_EPOCH};

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64).unwrap_or(0)
}
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use crate::paper_session::PaperAccountConfig;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CycleConfig {
    pub minimum_observations: u64,
    pub minimum_signal_evaluations: u64,
    pub session_minutes: u64,
    pub mode: String,
    #[serde(default)]
    pub paper_accounts: Vec<PaperAccountConfig>,
}

impl Default for CycleConfig {
    fn default() -> Self {
        Self {
            minimum_observations: 30,
            minimum_signal_evaluations: 8,
            session_minutes: 0,
            mode: "paper".to_owned(),
            paper_accounts: Vec::new(),
        }
    }
}

impl CycleConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.minimum_observations == 0 || self.minimum_observations > 1_000_000 {
            return Err("minimum_observations must be between 1 and 1000000".into());
        }
        if self.minimum_signal_evaluations == 0 || self.minimum_signal_evaluations > 1_000_000 {
            return Err("minimum_signal_evaluations must be between 1 and 1000000".into());
        }
        if self.session_minutes > 1440 {
            return Err("session_minutes must be 0 (continuous) or between 1 and 1440".into());
        }
        if self.mode != "research" && self.mode != "paper" {
            return Err("mode must be research or paper; live mode is not supported".into());
        }
        if self.paper_accounts.len() > 50 { return Err("at most 50 paper accounts are supported".into()); }
        let mut keys = std::collections::BTreeSet::new();
        for account in &self.paper_accounts {
            account.validate()?;
            if !keys.insert(format!("{}::{}", account.venue, account.symbol)) {
                return Err(format!("duplicate paper account for {}::{}", account.venue, account.symbol));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct CycleSnapshot {
    pub config: CycleConfig,
    pub phase: &'static str,
    pub active: bool,
    pub paused: bool,
    pub started_at_ms: Option<i64>,
    pub generation_id: String,
    pub elapsed_seconds: u64,
    /// Remaining independent observations before evaluation begins.
    pub observations_remaining: u64,
    /// Remaining signal evaluations before the paper session begins.
    pub signal_evaluations_remaining: u64,
    /// Non-zero only during the bounded paper-session phase.
    pub phase_seconds_remaining: u64,
    pub observations: u64,
    pub signal_evaluations: u64,
    pub mean_absolute_score: Option<f64>,
    pub mean_alignment: Option<f64>,
    pub mean_feature_values: BTreeMap<String, f64>,
    pub mean_weight_contributions: BTreeMap<String, [f64; 2]>,
    pub mean_attention: Vec<Vec<f64>>,
    pub buy_signals: u64,
    pub sell_signals: u64,
    pub close_signals: u64,
    pub wait_signals: u64,
    pub live_execution_enabled: bool,
    pub weight_policy: &'static str,
    pub note: &'static str,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OperatingCycle {
    config: CycleConfig,
    started_at_ms: Option<i64>,
    #[serde(default)]
    generation_id: String,
    #[serde(default)]
    paper_session_started_at_ms: Option<i64>,
    active: bool,
    #[serde(default)]
    paused: bool,
    observations: u64,
    signal_evaluations: u64,
    absolute_score_sum: f64,
    alignment_sum: f64,
    feature_sums: BTreeMap<String, f64>,
    feature_counts: BTreeMap<String, u64>,
    weight_contribution_sums: BTreeMap<String, [f64; 2]>,
    weight_contribution_counts: BTreeMap<String, u64>,
    attention_sums: Vec<Vec<f64>>,
    attention_observations: u64,
    buy_signals: u64,
    sell_signals: u64,
    close_signals: u64,
    wait_signals: u64,
}

impl Default for OperatingCycle {
    fn default() -> Self {
        Self {
            config: CycleConfig::default(),
            started_at_ms: None,
            generation_id: String::new(),
            paper_session_started_at_ms: None,
            active: false,
            paused: false,
            observations: 0,
            signal_evaluations: 0,
            absolute_score_sum: 0.0,
            alignment_sum: 0.0,
            feature_sums: BTreeMap::new(),
            feature_counts: BTreeMap::new(),
            weight_contribution_sums: BTreeMap::new(),
            weight_contribution_counts: BTreeMap::new(),
            attention_sums: Vec::new(),
            attention_observations: 0,
            buy_signals: 0,
            sell_signals: 0,
            close_signals: 0,
            wait_signals: 0,
        }
    }
}

impl OperatingCycle {
    pub fn configure(&mut self, config: CycleConfig) -> Result<CycleSnapshot, String> {
        config.validate()?;
        let current = self.snapshot();
        if current.active || current.paused {
            return Err("stop the current cycle before changing its configuration".into());
        }
        self.config = config;
        // A naturally completed or manually stopped cycle is a historical run.
        // Reconfiguration starts a fresh idle lifecycle instead of reusing the
        // previous start timestamp against the new phase durations.
        self.started_at_ms = None;
        self.paper_session_started_at_ms = None;
        self.active = false;
        self.paused = false;
        Ok(self.snapshot())
    }

    pub fn start(&mut self) -> CycleSnapshot {
        let started_at = now_ms();
        self.started_at_ms = Some(started_at);
        self.generation_id = format!("{}-{:032x}", started_at, rand::random::<u128>());
        self.paper_session_started_at_ms = None;
        self.active = true;
        self.paused = false;
        self.observations = 0;
        self.signal_evaluations = 0;
        self.absolute_score_sum = 0.0;
        self.alignment_sum = 0.0;
        self.feature_sums.clear();
        self.feature_counts.clear();
        self.weight_contribution_sums.clear();
        self.weight_contribution_counts.clear();
        self.attention_sums.clear();
        self.attention_observations = 0;
        self.buy_signals = 0;
        self.sell_signals = 0;
        self.close_signals = 0;
        self.wait_signals = 0;
        self.snapshot()
    }

    pub fn pause(&mut self) -> CycleSnapshot {
        if self.active { self.paused = true; }
        self.snapshot()
    }

    pub fn resume(&mut self) -> CycleSnapshot {
        if self.active { self.paused = false; }
        self.snapshot()
    }

    pub fn stop(&mut self) -> CycleSnapshot {
        self.active = false;
        self.paused = false;
        self.snapshot()
    }

    #[allow(dead_code)]
    pub fn is_active(&self) -> bool { self.snapshot().active }

    pub fn record_observation(&mut self) {
        if self.active && self.snapshot().phase == "observation" {
            self.observations = self.observations.saturating_add(1);
        }
    }

#[allow(clippy::too_many_arguments)]
    pub fn record_signal_evaluation(
        &mut self,
        score: f64,
        alignment: f64,
        decision: &str,
        features: &BTreeMap<String, f64>,
        attention: &[Vec<f64>],
        attended_features: &[f64],
        bullish_weights: &BTreeMap<String, f64>,
        bearish_weights: &BTreeMap<String, f64>,
    ) {
        if self.active && self.snapshot().phase == "weight_evaluation" && score.is_finite() && alignment.is_finite() {
            self.signal_evaluations = self.signal_evaluations.saturating_add(1);
            if self.signal_evaluations >= self.config.minimum_signal_evaluations
                && self.paper_session_started_at_ms.is_none()
            {
                self.paper_session_started_at_ms = Some(now_ms());
            }
            self.absolute_score_sum += score.abs();
            self.alignment_sum += alignment;
            for (name, value) in features {
                if value.is_finite() {
                    *self.feature_sums.entry(name.clone()).or_insert(0.0) += value;
                    *self.feature_counts.entry(name.clone()).or_insert(0) += 1;
                }
            }
            for (index, name) in crate::edge_strategy::FEATURE_NAMES.iter().enumerate() {
                if let (Some(attended), Some(bullish), Some(bearish)) = (attended_features.get(index), bullish_weights.get(*name), bearish_weights.get(*name)) {
                    if attended.is_finite() && bullish.is_finite() && bearish.is_finite() {
                        let sum = self.weight_contribution_sums.entry((*name).to_owned()).or_insert([0.0, 0.0]);
                        sum[0] += attended * bullish;
                        sum[1] += attended * bearish;
                        *self.weight_contribution_counts.entry((*name).to_owned()).or_insert(0) += 1;
                    }
                }
            }
            if !attention.is_empty() && attention.iter().all(|row| row.iter().all(|value| value.is_finite())) {
                if self.attention_sums.is_empty() {
                    self.attention_sums = attention.iter().map(|row| vec![0.0; row.len()]).collect();
                }
                if self.attention_sums.len() == attention.len()
                    && self.attention_sums.iter().zip(attention).all(|(sum, row)| sum.len() == row.len()) {
                    for (sum_row, value_row) in self.attention_sums.iter_mut().zip(attention) {
                        for (sum, value) in sum_row.iter_mut().zip(value_row) { *sum += value; }
                    }
                    self.attention_observations = self.attention_observations.saturating_add(1);
                }
            }
            match decision {
                "buy" => self.buy_signals = self.buy_signals.saturating_add(1),
                "sell" => self.sell_signals = self.sell_signals.saturating_add(1),
                "close" => self.close_signals = self.close_signals.saturating_add(1),
                _ => self.wait_signals = self.wait_signals.saturating_add(1),
            }
        }
    }

    pub fn snapshot(&self) -> CycleSnapshot {
        let now = now_ms();
        let elapsed_seconds = self.started_at_ms
            .map(|started| ((now - started).max(0) / 1000) as u64)
            .unwrap_or(0);
        let session_seconds = self.config.session_minutes * 60;
        let paper_elapsed_seconds = self.paper_session_started_at_ms
            .map(|started| ((now - started).max(0) / 1000) as u64)
            .unwrap_or(0);
        let (phase, phase_seconds_remaining) = if self.started_at_ms.is_none() {
            ("idle", 0)
        } else if !self.active {
            ("stopped", 0)
        } else if self.paused {
            ("paused", 0)
        } else if self.observations < self.config.minimum_observations {
            ("observation", 0)
        } else if self.signal_evaluations < self.config.minimum_signal_evaluations {
            ("weight_evaluation", 0)
        } else if session_seconds == 0 || paper_elapsed_seconds < session_seconds {
            ("paper_session", if session_seconds == 0 { 0 } else { session_seconds - paper_elapsed_seconds })
        } else {
            ("completed", 0)
        };
        let observations_remaining = if phase == "observation" {
            self.config.minimum_observations.saturating_sub(self.observations)
        } else { 0 };
        let signal_evaluations_remaining = if phase == "weight_evaluation" {
            self.config.minimum_signal_evaluations.saturating_sub(self.signal_evaluations)
        } else { 0 };
        CycleSnapshot {
            config: self.config.clone(),
            phase,
            active: self.active && phase != "completed" && !self.paused,
            paused: self.active && self.paused,
            started_at_ms: self.started_at_ms,
            generation_id: self.generation_id.clone(),
            elapsed_seconds,
            observations_remaining,
            signal_evaluations_remaining,
            phase_seconds_remaining,
            observations: self.observations,
            signal_evaluations: self.signal_evaluations,
            mean_absolute_score: if self.signal_evaluations > 0 { Some(self.absolute_score_sum / self.signal_evaluations as f64) } else { None },
            mean_alignment: if self.signal_evaluations > 0 { Some(self.alignment_sum / self.signal_evaluations as f64) } else { None },
            mean_feature_values: self.feature_sums.iter().map(|(name, sum)| {
                let count = self.feature_counts.get(name).copied().unwrap_or(0);
                (name.clone(), if count > 0 { sum / count as f64 } else { 0.0 })
            }).collect(),
            mean_weight_contributions: self.weight_contribution_sums.iter().map(|(name, sums)| {
                let count = self.weight_contribution_counts.get(name).copied().unwrap_or(0);
                (name.clone(), if count > 0 { [sums[0] / count as f64, sums[1] / count as f64] } else { [0.0, 0.0] })
            }).collect(),
            mean_attention: if self.attention_observations > 0 {
                self.attention_sums.iter().map(|row| row.iter().map(|value| value / self.attention_observations as f64).collect()).collect()
            } else { Vec::new() },
            buy_signals: self.buy_signals,
            sell_signals: self.sell_signals,
            close_signals: self.close_signals,
            wait_signals: self.wait_signals,
            live_execution_enabled: false,
            weight_policy: "baseline_locked_during_session; validation_is_observational_not_online_training",
            note: "Observation and weight-evaluation phases advance only after their configured evidence counts are met. The paper session begins after those counts. A session_minutes value of zero means it runs continuously until explicitly stopped; a positive value is an optional session cap, not an edge lifetime or learning timer. The session phase runs isolated quote-currency paper ledgers using observed bid/ask fills with configured fees and slippage. No broker orders are sent and live execution remains disabled.",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_requested_cycle_and_keep_live_disabled() {
        let cycle = OperatingCycle::default();
        let snapshot = cycle.snapshot();
        assert_eq!(snapshot.config.minimum_observations, 30);
        assert_eq!(snapshot.config.minimum_signal_evaluations, 8);
        assert_eq!(snapshot.config.mode, "paper");
        assert!(!snapshot.live_execution_enabled);
    }

    #[test]
    fn live_mode_is_rejected() {
        let mut cycle = OperatingCycle::default();
        let config = CycleConfig { mode: "live".into(), ..CycleConfig::default() };
        assert!(cycle.configure(config).is_err());
    }

    #[test]
    fn completed_cycle_can_be_reconfigured_into_a_fresh_idle_cycle() {
        let mut cycle = OperatingCycle::default();
        cycle.config.session_minutes = 1;
        cycle.start();
        cycle.observations = cycle.config.minimum_observations;
        cycle.signal_evaluations = cycle.config.minimum_signal_evaluations;
        cycle.paper_session_started_at_ms =
            Some(now_ms() - (cycle.config.session_minutes as i64 * 60_000) - 1);
        assert_eq!(cycle.snapshot().phase, "completed");
        let next = CycleConfig { minimum_observations: 10, ..CycleConfig::default() };
        cycle.configure(next).unwrap();
        assert_eq!(cycle.snapshot().phase, "idle");
        assert!(!cycle.snapshot().active);
    }

    #[test]
    fn phases_advance_on_evidence_counts_not_elapsed_minutes() {
        let mut cycle = OperatingCycle::default();
        cycle.start();
        assert_eq!(cycle.snapshot().phase, "observation");
        for _ in 0..cycle.config.minimum_observations {
            cycle.record_observation();
        }
        let evaluation = cycle.snapshot();
        assert_eq!(evaluation.phase, "weight_evaluation");
        assert_eq!(evaluation.observations_remaining, 0);
        assert_eq!(evaluation.signal_evaluations_remaining, 8);
        assert_eq!(evaluation.phase_seconds_remaining, 0);

        let empty = BTreeMap::new();
        for _ in 0..cycle.config.minimum_signal_evaluations {
            cycle.record_signal_evaluation(0.2, 0.1, "wait", &empty, &[], &[], &empty, &empty);
        }
        let paper = cycle.snapshot();
        assert_eq!(paper.phase, "paper_session");
        assert_eq!(paper.signal_evaluations_remaining, 0);
        assert_eq!(paper.phase_seconds_remaining, 0);
    }

    #[test]
    fn default_poke_session_is_continuous_until_explicitly_stopped() {
        let mut cycle = OperatingCycle::default();
        assert_eq!(cycle.snapshot().config.session_minutes, 0);
        cycle.start();
        cycle.observations = cycle.config.minimum_observations;
        cycle.signal_evaluations = cycle.config.minimum_signal_evaluations;
        cycle.paper_session_started_at_ms = Some(now_ms() - 86_400_000);
        let snapshot = cycle.snapshot();
        assert_eq!(snapshot.phase, "paper_session");
        assert!(snapshot.active);
        assert_eq!(snapshot.phase_seconds_remaining, 0);
    }

    #[test]
    fn pause_and_resume_preserve_cycle_evidence_without_advancing_phases() {
        let mut cycle = OperatingCycle::default();
        cycle.start();
        cycle.record_observation();
        let observations = cycle.snapshot().observations;
        let paused = cycle.pause();
        assert_eq!(paused.phase, "paused");
        assert!(paused.paused);
        assert!(!paused.active);
        assert!(cycle.configure(CycleConfig::default()).is_err());
        cycle.record_observation();
        assert_eq!(cycle.snapshot().observations, observations);
        let resumed = cycle.resume();
        assert!(resumed.active);
        assert!(!resumed.paused);
        assert_eq!(resumed.observations, observations);
    }

    #[test]
    fn active_cycle_cannot_be_reconfigured() {
        let mut cycle = OperatingCycle::default();
        cycle.start();
        assert!(cycle.configure(CycleConfig::default()).is_err());
    }

    #[test]
    fn aggregates_feature_activations_and_attention_without_mutating_weights() {
        let mut cycle = OperatingCycle::default();
        cycle.start();
        let features = BTreeMap::from([("order_flow_imbalance".to_owned(), 0.8), ("funding_pressure".to_owned(), 0.2)]);
        cycle.observations = cycle.config.minimum_observations;
        let weights = BTreeMap::from([("order_flow_imbalance".to_owned(), 0.7), ("funding_pressure".to_owned(), -0.1)]);
        let bearish = BTreeMap::from([("order_flow_imbalance".to_owned(), -0.7), ("funding_pressure".to_owned(), -0.1)]);
        cycle.record_signal_evaluation(0.6, -0.4, "buy", &features, &[vec![0.25, 0.75]], &[0.5, 0.2], &weights, &bearish);
        let snapshot = cycle.snapshot();
        assert_eq!(snapshot.signal_evaluations, 1);
        assert_eq!(snapshot.mean_feature_values.get("order_flow_imbalance"), Some(&0.8));
        assert_eq!(snapshot.mean_attention, vec![vec![0.25, 0.75]]);
        assert_eq!(snapshot.mean_weight_contributions.get("order_flow_imbalance"), Some(&[0.35, -0.35]));
        assert!(!snapshot.live_execution_enabled);
    }
}
