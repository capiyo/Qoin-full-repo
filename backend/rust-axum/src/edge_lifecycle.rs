//! Causal, instrument-scoped edge lifecycle and independent temporal-scale learners.
//! State advances once per completed provider window; no wall-clock expiry timer is used.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::adaptive_mechanics::{
    AdaptiveMechanicsDecision, AdaptiveWindowSnapshot, TemporalCalibrationState,
    ADAPTIVE_MECHANICS_MODEL_VERSION, ADAPTIVE_WINDOW_DURATION_MS,
};

const SCALE_NAMES: [&str; 3] = ["short", "developing", "long"];

fn default_gap_confidence_multiplier() -> f64 { 1.0 }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TemporalScaleLearner {
    pub name: String,
    pub observations: u64,
    #[serde(default)]
    pub effective_horizon_windows: u64,
    pub strength_mean: f64,
    pub strength_m2: f64,
    pub relationship_stability: f64,
    pub convergence: f64,
    pub maturity: f64,
    pub decay_pressure: f64,
    pub confidence: f64,
    /// Confidence discount retained across unclassified provider gaps.
    #[serde(default = "default_gap_confidence_multiplier")]
    pub gap_confidence_multiplier: f64,
    pub uncertainty: f64,
    pub completed_outcomes: u64,
    pub successful_outcomes: u64,
    pub last_event_time_ms: Option<i64>,
}

impl TemporalScaleLearner {
    fn new(name: &str, calibration: &TemporalCalibrationState) -> Self {
        Self { name: name.to_owned(), observations: 0, effective_horizon_windows: 0, strength_mean: 0.0,
            strength_m2: 0.0, relationship_stability: 0.0, convergence: 0.0,
            maturity: 0.0, decay_pressure: 1.0, confidence: 0.0,
            gap_confidence_multiplier: 1.0, uncertainty: 1.0,
            completed_outcomes: calibration.scale_completed_outcomes.get(name).copied().unwrap_or(0),
            successful_outcomes: calibration.scale_timely_outcomes.get(name).copied().unwrap_or(0),
            last_event_time_ms: None }
    }

    fn observe(&mut self, strength: f64, stability: f64, event_time_ms: i64, horizon_windows: u64) {
        // Each learner uses its own currently estimated horizon and its own
        // accumulated evidence; no universal temporal duration is imposed.
        let horizon = horizon_windows.max(1);
        self.effective_horizon_windows = horizon;
        let alpha = (2.0 / (horizon as f64 + 1.0)).clamp(0.01, 1.0);
        let previous = self.strength_mean;
        self.strength_mean += alpha * (strength - self.strength_mean);
        self.strength_m2 += (strength - previous) * (strength - self.strength_mean);
        let movement = (self.strength_mean - previous).abs().clamp(0.0, 1.0);
        self.relationship_stability += alpha * (stability - self.relationship_stability);
        self.convergence += alpha * ((1.0 - movement) - self.convergence);
        self.maturity = (self.observations as f64 / (self.observations as f64 + horizon as f64)).clamp(0.0, 1.0);
        self.decay_pressure = (1.0 - self.strength_mean.max(0.0)) * (1.0 - self.relationship_stability);
        self.observations = self.observations.saturating_add(1);
        let sample_confidence = self.observations as f64 / (self.observations as f64 + horizon as f64);
        self.confidence = (sample_confidence * self.relationship_stability
            * (0.5 + 0.5 * self.convergence) * self.gap_confidence_multiplier).clamp(0.0, 1.0);
        self.uncertainty = 1.0 - self.confidence;
        self.last_event_time_ms = Some(event_time_ms);
    }

    pub fn record_outcome(&mut self, success: bool, available_at_ms: i64, decision_time_ms: i64) -> Result<(), &'static str> {
        if available_at_ms <= decision_time_ms { return Err("outcome must become available after its decision"); }
        self.completed_outcomes = self.completed_outcomes.saturating_add(1);
        if success { self.successful_outcomes = self.successful_outcomes.saturating_add(1); }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EdgeTransition {
    pub from: String,
    pub to: String,
    pub event_time_ms: i64,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EdgeLifecycleState {
    pub instrument_id: String,
    pub venue_id: String,
    pub schema_fingerprint: String,
    #[serde(default)]
    pub model_version: String,
    pub edge_id: String,
    pub generation: u64,
    pub relationship_fingerprint: String,
    pub direction: String,
    #[serde(default)]
    pub originating_scale: String,
    pub lifecycle_status: String,
    pub first_detectable_at_ms: i64,
    pub relationship_formed_at_ms: i64,
    pub first_mature_at_ms: Option<i64>,
    pub validated_at_ms: Option<i64>,
    pub decision_eligible_at_ms: Option<i64>,
    pub first_deterioration_at_ms: Option<i64>,
    pub expired_at_ms: Option<i64>,
    pub invalidated_at_ms: Option<i64>,
    pub strength: f64,
    pub maximum_strength: f64,
    #[serde(default)]
    pub peak_strength_at_ms: Option<i64>,
    pub maturity: f64,
    pub decay_progression: f64,
    pub estimated_remaining_validity_windows: u64,
    pub last_event_time_ms: i64,
    #[serde(default)]
    pub data_availability_status: String,
    #[serde(default)]
    pub missed_observation_windows: u64,
    pub dominant_scale: String,
    #[serde(default)]
    pub conflicting_scales: bool,
    pub scales: Vec<TemporalScaleLearner>,
    pub transitions: Vec<EdgeTransition>,
    #[serde(default)]
    pub supersedes_edge_id: Option<String>,
    #[serde(default)]
    pub superseded_transition: Option<EdgeTransition>,
}

impl EdgeLifecycleState {
    fn new(snapshot: &AdaptiveWindowSnapshot, decision: &AdaptiveMechanicsDecision,
           generation: u64, relationship_fingerprint: String, direction: String,
           calibration: &TemporalCalibrationState) -> Self {
        let edge_id = edge_identity(&snapshot.instrument_id, &snapshot.venue_id,
            &decision.schema_fingerprint, &relationship_fingerprint, &direction,
            &decision.temporal.dominant_scale, generation);
        Self {
            instrument_id: snapshot.instrument_id.clone(), venue_id: snapshot.venue_id.clone(),
            schema_fingerprint: decision.schema_fingerprint.clone(),
            model_version: ADAPTIVE_MECHANICS_MODEL_VERSION.to_owned(), edge_id, generation,
            relationship_fingerprint, direction, originating_scale: decision.temporal.dominant_scale.clone(),
            lifecycle_status: "DETECTED".into(),
            first_detectable_at_ms: snapshot.event_time_cutoff_ms,
            relationship_formed_at_ms: snapshot.event_time_cutoff_ms,
            first_mature_at_ms: None, validated_at_ms: None, decision_eligible_at_ms: None,
            first_deterioration_at_ms: None, expired_at_ms: None, invalidated_at_ms: None,
            strength: decision.score.abs(), maximum_strength: decision.score.abs(),
            peak_strength_at_ms: Some(snapshot.event_time_cutoff_ms),
            maturity: 0.0, decay_progression: 0.0,
            estimated_remaining_validity_windows: decision.temporal.edge_validity_horizon_windows,
            last_event_time_ms: snapshot.event_time_cutoff_ms,
            data_availability_status: "FRESH".into(),
            missed_observation_windows: 0,
            dominant_scale: decision.temporal.dominant_scale.clone(),
            conflicting_scales: false,
            scales: SCALE_NAMES.iter().map(|name| TemporalScaleLearner::new(name, calibration)).collect(),
            transitions: vec![EdgeTransition { from: "NONE".into(), to: "DETECTED".into(),
                event_time_ms: snapshot.event_time_cutoff_ms, reason: "first causal observation for this edge generation".into() }],
            supersedes_edge_id: None,
            superseded_transition: None,
        }
    }

    fn transition(&mut self, next: &str, at: i64, reason: &str) {
        if self.lifecycle_status == next { return; }
        self.transitions.push(EdgeTransition { from: self.lifecycle_status.clone(),
            to: next.to_owned(), event_time_ms: at, reason: reason.to_owned() });
        if self.transitions.len() > 96 { self.transitions.remove(0); }
        self.lifecycle_status = next.to_owned();
    }

    pub fn advance(&mut self, snapshot: &AdaptiveWindowSnapshot, decision: &AdaptiveMechanicsDecision,
                   minimum_coverage: f64) -> Result<(), &'static str> {
        if snapshot.instrument_id != self.instrument_id || snapshot.venue_id != self.venue_id
            || snapshot.event_time_cutoff_ms <= self.last_event_time_ms {
            return Err("edge lifecycle requires a strictly later window for the same instrument and venue");
        }
        if decision.schema_fingerprint != self.schema_fingerprint {
            return Err("edge lifecycle schema identity changed");
        }
        let elapsed_ms = snapshot.event_time_cutoff_ms - self.last_event_time_ms;
        let prior_scale_confidence = self.scales.iter().map(|scale| scale.confidence).collect::<Vec<_>>();
        self.missed_observation_windows = (elapsed_ms / ADAPTIVE_WINDOW_DURATION_MS)
            .saturating_sub(1).max(0) as u64;
        let gap_discount = if self.missed_observation_windows > 0 {
            1.0 / (1.0 + self.missed_observation_windows as f64)
        } else {
            1.0
        };
        self.data_availability_status = if self.missed_observation_windows > 0 {
            for scale in &mut self.scales {
                scale.gap_confidence_multiplier =
                    (scale.gap_confidence_multiplier * gap_discount).clamp(0.0, 1.0);
                scale.confidence = (scale.confidence * gap_discount).clamp(0.0, 1.0);
                scale.uncertainty = 1.0 - scale.confidence;
            }
            "UNCLASSIFIED_NO_EVENT_GAP".into()
        } else if decision.coverage < minimum_coverage {
            "INSUFFICIENT_FEATURE_COVERAGE".into()
        } else if decision.temporal.lifecycle_status == "DATA_UNAVAILABLE" {
            "STALE_MARKET_DATA".into()
        } else {
            "FRESH".into()
        };
        let strength = decision.score.abs().clamp(0.0, 1.0);
        if matches!(decision.action.as_str(), "buy" | "sell") && decision.action != self.direction {
            self.invalidated_at_ms = Some(snapshot.event_time_cutoff_ms);
            self.record_terminal_scale_outcomes(snapshot.event_time_cutoff_ms)?;
            self.transition("INVALIDATED", snapshot.event_time_cutoff_ms, "directional relationship reversed");
            self.last_event_time_ms = snapshot.event_time_cutoff_ms;
            return Ok(());
        }
        if decision.coverage < minimum_coverage {
            // Missing features are not evidence of expiry or inactivity.
            self.last_event_time_ms = snapshot.event_time_cutoff_ms;
            return Ok(());
        }
        let stability = decision.temporal.relationship_stability.clamp(0.0, 1.0);
        for (index, scale) in self.scales.iter_mut().enumerate() {
            let horizon = decision.temporal.scales.iter()
                .find(|estimate| estimate.name == scale.name)
                .map(|estimate| estimate.observation_horizon_windows)
                .unwrap_or(decision.temporal.observation_horizon_windows);
            scale.observe(decision.score.clamp(-1.0, 1.0), stability, snapshot.event_time_cutoff_ms, horizon);
            if self.missed_observation_windows > 0 {
                // New evidence may improve the base estimate, but it cannot
                // erase the confidence penalty caused by the intervening gap.
                scale.confidence = scale.confidence.min(
                    (prior_scale_confidence[index] * gap_discount).clamp(0.0, 1.0),
                );
                scale.uncertainty = 1.0 - scale.confidence;
            }
        }
        self.strength = strength;
        if strength > self.maximum_strength {
            self.maximum_strength = strength;
            self.peak_strength_at_ms = Some(snapshot.event_time_cutoff_ms);
        }
        self.maturity = decision.temporal.opportunity_maturity.clamp(0.0, 1.0);
        self.estimated_remaining_validity_windows = decision.temporal.edge_validity_horizon_windows;
        self.dominant_scale = self.scales.iter()
            .max_by(|a,b| {
                let score = |scale: &TemporalScaleLearner| {
                    let outcome_quality = (scale.successful_outcomes as f64 + 1.0)
                        / (scale.completed_outcomes as f64 + 2.0);
                    scale.confidence * scale.maturity * scale.relationship_stability * outcome_quality
                };
                score(a).total_cmp(&score(b))
            })
            .map(|scale| scale.name.clone()).unwrap_or_else(|| "developing".into());
        let confident_scales = self.scales.iter().filter(|scale|
            scale.confidence >= 0.2 && scale.strength_mean.abs() >= 0.1).collect::<Vec<_>>();
        self.conflicting_scales = confident_scales.iter().any(|scale| scale.strength_mean > 0.0)
            && confident_scales.iter().any(|scale| scale.strength_mean < 0.0);
        let deterioration = self.maximum_strength > 0.0
            && strength < self.maximum_strength
            && (self.maximum_strength - strength) / self.maximum_strength >= 0.18;
        if deterioration {
            self.first_deterioration_at_ms.get_or_insert(snapshot.event_time_cutoff_ms);
            self.decay_progression = ((self.maximum_strength - strength) / self.maximum_strength).clamp(0.0, 1.0);
        }
        let scale_confidence = self.scales.iter().map(|scale| scale.confidence).fold(0.0_f64, f64::max);
        let next = if self.decay_progression >= 0.85 {
            self.expired_at_ms = Some(snapshot.event_time_cutoff_ms);
            "EXPIRED"
        } else if decision.temporal.decision_eligible
            && matches!(decision.action.as_str(), "buy" | "sell")
            && scale_confidence >= 0.35
            && decision.temporal.temporal_confidence >= 0.35
            && self.lifecycle_status == "VALIDATED" {
            self.decision_eligible_at_ms.get_or_insert(snapshot.event_time_cutoff_ms);
            "DECISION_ELIGIBLE"
        } else if self.maturity >= 0.55 && scale_confidence >= 0.35
            && decision.temporal.temporal_confidence >= 0.35 {
            self.first_mature_at_ms.get_or_insert(snapshot.event_time_cutoff_ms);
            self.validated_at_ms.get_or_insert(snapshot.event_time_cutoff_ms);
            "VALIDATED"
        } else if self.maturity >= 0.55 {
            self.first_mature_at_ms.get_or_insert(snapshot.event_time_cutoff_ms);
            "MATURING"
        } else if self.scales.iter().map(|scale| scale.observations).max().unwrap_or(0) >= 2 {
            "DEVELOPING"
        } else { "DETECTED" };
        if next == "EXPIRED" {
            self.record_terminal_scale_outcomes(snapshot.event_time_cutoff_ms)?;
        }
        self.transition(next, snapshot.event_time_cutoff_ms,
            if next == "EXPIRED" { "observed edge-strength decay crossed lifecycle invalidation boundary" }
            else { "completed-window evidence advanced edge lifecycle" });
        self.last_event_time_ms = snapshot.event_time_cutoff_ms;
        Ok(())
    }

    fn record_terminal_scale_outcomes(&mut self, available_at_ms: i64) -> Result<(), &'static str> {
        let timely = self.decision_eligible_at_ms.is_some_and(|eligible|
            self.first_deterioration_at_ms.is_none_or(|deteriorated| eligible <= deteriorated));
        let decision_time = self.decision_eligible_at_ms.unwrap_or(self.first_detectable_at_ms);
        for scale in &mut self.scales {
            scale.record_outcome(timely, available_at_ms, decision_time)?;
        }
        Ok(())
    }

    pub fn validate_checkpoint(
        &self,
        instrument_id: &str,
        venue_id: &str,
        schema_fingerprint: &str,
    ) -> Result<(), &'static str> {
        let unit_values = [
            self.strength, self.maximum_strength, self.maturity, self.decay_progression,
        ];
        if self.instrument_id != instrument_id || self.venue_id != venue_id
            || self.schema_fingerprint != schema_fingerprint
            || self.edge_id.trim().is_empty() || self.generation == 0
            || self.relationship_fingerprint.trim().is_empty()
            || self.last_event_time_ms <= 0
            || unit_values.iter().any(|value| !value.is_finite() || !(0.0..=1.0).contains(value))
            || self.scales.len() != SCALE_NAMES.len()
            || self.scales.iter().any(|scale| {
                !SCALE_NAMES.contains(&scale.name.as_str())
                    || !scale.strength_mean.is_finite() || !(-1.0..=1.0).contains(&scale.strength_mean)
                    || !scale.strength_m2.is_finite() || scale.strength_m2 < 0.0
                    || !scale.relationship_stability.is_finite() || !(0.0..=1.0).contains(&scale.relationship_stability)
                    || !scale.convergence.is_finite() || !(0.0..=1.0).contains(&scale.convergence)
                    || !scale.maturity.is_finite() || !(0.0..=1.0).contains(&scale.maturity)
                    || !scale.decay_pressure.is_finite() || !(0.0..=1.0).contains(&scale.decay_pressure)
                    || !scale.confidence.is_finite() || !(0.0..=1.0).contains(&scale.confidence)
                    || !scale.uncertainty.is_finite() || !(0.0..=1.0).contains(&scale.uncertainty)
                    || !scale.gap_confidence_multiplier.is_finite()
                    || !(0.0..=1.0).contains(&scale.gap_confidence_multiplier)
            })
            || self.transitions.len() > 96
        {
            return Err("persisted edge lifecycle checkpoint failed identity or state validation");
        }
        Ok(())
    }

    pub fn execution_eligible(&self, at_ms: i64) -> bool {
        self.lifecycle_status == "DECISION_ELIGIBLE"
            && self.expired_at_ms.is_none() && self.invalidated_at_ms.is_none()
            && self.last_event_time_ms <= at_ms
    }
}

pub fn relationship_fingerprint(decision: &AdaptiveMechanicsDecision) -> String {
    let mut canonical = decision.schema_fingerprint.clone();
    // Attention and learned relationship topology form the stable QoinVector
    // relationship signature; instantaneous feature coordinates remain temporal
    // observations and are allowed to move without manufacturing a new edge.
    for row in &decision.attention {
        for weight in row {
            let attention_class = if *weight >= 0.35 { 1 } else if *weight <= 0.05 { -1 } else { 0 };
            canonical.push_str(&format!("|attention:{attention_class}"));
        }
    }
    for row in &decision.learned_relationships {
        for value in row {
            let relationship_class = if *value >= 0.35 { 1 } else if *value <= -0.35 { -1 } else { 0 };
            canonical.push_str(&format!("|{relationship_class}"));
        }
    }
    digest_hex(Sha256::digest(canonical.as_bytes()))
}

fn digest_hex(bytes: impl AsRef<[u8]>) -> String {
    let mut output = String::with_capacity(bytes.as_ref().len() * 2);
    for byte in bytes.as_ref() {
        use std::fmt::Write;
        let _ = write!(output, "{byte:02x}");
    }
    output
}

fn edge_identity(instrument: &str, venue: &str, schema: &str, relationship: &str,
                 direction: &str, temporal_scale: &str, generation: u64) -> String {
    let value = format!(
        "{}|{instrument}|{venue}|{schema}|{relationship}|{direction}|{temporal_scale}|{generation}",
        ADAPTIVE_MECHANICS_MODEL_VERSION,
    );
    digest_hex(Sha256::digest(value.as_bytes()))
}

// Compatibility wrapper retained for callers that do not supply calibration.
#[allow(dead_code)]
pub fn advance_edge(
    previous: Option<EdgeLifecycleState>,
    snapshot: &AdaptiveWindowSnapshot,
    decision: &AdaptiveMechanicsDecision,
    minimum_coverage: f64,
) -> Result<EdgeLifecycleState, &'static str> {
    advance_edge_with_calibration(previous, snapshot, decision, minimum_coverage,
        &TemporalCalibrationState::default())
}

pub fn advance_edge_with_calibration(
    previous: Option<EdgeLifecycleState>,
    snapshot: &AdaptiveWindowSnapshot,
    decision: &AdaptiveMechanicsDecision,
    minimum_coverage: f64,
    calibration: &TemporalCalibrationState,
) -> Result<EdgeLifecycleState, &'static str> {
    let fingerprint = relationship_fingerprint(decision);
    let previous = previous.filter(|state|
        state.model_version == ADAPTIVE_MECHANICS_MODEL_VERSION
    );
    match previous {
        Some(mut state) if state.relationship_fingerprint == fingerprint
            && state.schema_fingerprint == decision.schema_fingerprint
            && (decision.action == "neutral" || decision.action == state.direction)
            && state.lifecycle_status != "EXPIRED" && state.lifecycle_status != "INVALIDATED" => {
                state.advance(snapshot, decision, minimum_coverage)?;
                Ok(state)
            }
        Some(state) if decision.action == "neutral"
            && state.relationship_fingerprint == fingerprint
            && state.schema_fingerprint == decision.schema_fingerprint => Ok(state),
        previous => {
            let generation = previous.as_ref().map(|state| state.generation.saturating_add(1)).unwrap_or(1);
            let direction = if matches!(decision.action.as_str(), "buy" | "sell") {
                decision.action.clone()
            } else { "neutral".to_owned() };
            let mut next = EdgeLifecycleState::new(snapshot, decision, generation, fingerprint, direction, calibration);
            if let Some(previous) = previous {
                if previous.lifecycle_status != "EXPIRED" && previous.lifecycle_status != "INVALIDATED" {
                    let transition = EdgeTransition {
                        from: previous.lifecycle_status.clone(),
                        to: "INVALIDATED".into(),
                        event_time_ms: snapshot.event_time_cutoff_ms,
                        reason: if previous.direction != next.direction {
                            "directional opportunity reversed".into()
                        } else {
                            "seven-variable relationship fingerprint materially changed".into()
                        },
                    };
                    next.supersedes_edge_id = Some(previous.edge_id);
                    next.superseded_transition = Some(transition);
                }
            }
            Ok(next)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adaptive_mechanics::{AdaptiveTemporalEstimate, AdaptiveMechanicsDecision, AdaptiveWindowSnapshot, AdaptiveVariableObservation};

    fn fixture(time: i64, score: f64) -> (AdaptiveWindowSnapshot, AdaptiveMechanicsDecision) {
        let snapshot = AdaptiveWindowSnapshot { instrument_id:"EURUSD".into(), venue_id:"venue".into(),
            window_start_ms:time-300_000,event_time_cutoff_ms:time,variables:vec![AdaptiveVariableObservation{
                key:"flow".into(),value:Some(score),quality:1.0,source:"provider".into(),
                event_time_ms:time-1,available_at_ms:time-1}],spread_bps:Some(1.0),spread_age_ms:Some(1)};
        let decision = AdaptiveMechanicsDecision { instrument_id:"EURUSD".into(),venue_id:"venue".into(),
            schema_fingerprint:"schema".into(),feature_names:vec!["flow".into()],feature_values:vec![Some(score)],
            availability:vec![true],coverage:1.0,attention:vec![vec![1.0]],learned_relationships:vec![vec![0.8]],
            attended_features:vec![score],directional_contributions:vec![score],
            cross_variable_contributions:vec![],active_cross_variable_dependencies:vec![],
            directional_weights:vec![1.0],directional_weight_observations:vec![0],directional_outcomes_matured:0,
            learned_weighted_features:vec![Some(score)],live_weighted_features:vec![Some(score)],
            score,action:if score>=0.0{"buy"}else{"sell"}.into(),
            reason:"fixture".into(),warmup_complete:true,evidence_readiness:crate::adaptive_mechanics::EvidenceReadiness::default(),temporal:AdaptiveTemporalEstimate{
                relationship_stability:0.9,opportunity_maturity:0.7,edge_validity_horizon_windows:4,
                temporal_confidence:0.8,decision_eligible:true,..AdaptiveTemporalEstimate::default()}};
        (snapshot,decision)
    }

    #[test]
    fn continuing_edge_keeps_identity_and_updates_independent_scale_learners() {
        let (first, decision) = fixture(300_000,0.8);
        let state = advance_edge(None,&first,&decision,0.5).unwrap();
        let id = state.edge_id.clone();
        let (next, decision) = fixture(600_000,0.75);
        let state = advance_edge(Some(state),&next,&decision,0.5).unwrap();
        assert_eq!(state.edge_id,id);
        assert_eq!(state.scales.len(),3);
        assert!(state.scales.iter().all(|scale|scale.observations==1));
    }

    #[test]
    fn schema_fingerprint_change_starts_a_new_edge_generation() {
        let (first, decision) = fixture(300_000, 0.8);
        let previous = advance_edge(None, &first, &decision, 0.5).unwrap();
        let (next, mut changed_schema) = fixture(600_000, 0.8);
        changed_schema.schema_fingerprint = "new-schema".into();
        let replacement = advance_edge(Some(previous.clone()), &next, &changed_schema, 0.5).unwrap();
        assert!(replacement.generation > previous.generation);
        assert_ne!(replacement.edge_id, previous.edge_id);
        assert_eq!(replacement.schema_fingerprint, "new-schema");
        assert_eq!(replacement.supersedes_edge_id.as_deref(), Some(previous.edge_id.as_str()));
        assert_eq!(replacement.maturity, 0.0);
        assert!(replacement.scales.iter().all(|scale| scale.observations == 0));
        assert!(replacement.validate_checkpoint("EURUSD", "venue", "new-schema").is_ok());
        assert!(replacement.validate_checkpoint("EURUSD", "venue", "schema").is_err());
    }

    #[test]
    fn direction_reversal_invalidates_and_new_generation_does_not_inherit_maturity() {
        let (first, decision) = fixture(300_000,0.8);
        let state = advance_edge(None,&first,&decision,0.5).unwrap();
        let (next, mut reversed) = fixture(600_000,-0.8);
        reversed.learned_relationships[0][0] = -0.8;
        let replacement = advance_edge(Some(state.clone()),&next,&reversed,0.5).unwrap();
        assert!(replacement.generation > state.generation);
        assert_ne!(replacement.edge_id,state.edge_id);
        assert_eq!(replacement.maturity,0.0);
        assert_eq!(replacement.supersedes_edge_id.as_deref(),Some(state.edge_id.as_str()));
        assert_eq!(replacement.superseded_transition.as_ref().map(|transition|transition.to.as_str()),Some("INVALIDATED"));
    }

    #[test]
    fn data_gap_preserves_edge_evidence_and_discounts_confidence() {
        let (first, decision) = fixture(300_000, 0.8);
        let state = advance_edge(None, &first, &decision, 0.5).unwrap();
        let (next, decision) = fixture(600_000, 0.8);
        let mut state = advance_edge(Some(state), &next, &decision, 0.5).unwrap();
        let observations_before = state.scales.iter().map(|scale| scale.observations).collect::<Vec<_>>();
        let confidence_before = state.scales.iter().map(|scale| scale.confidence).collect::<Vec<_>>();
        let (after_gap, decision) = fixture(1_200_000, 0.8);
        state = advance_edge(Some(state), &after_gap, &decision, 0.5).unwrap();
        assert_eq!(state.data_availability_status, "UNCLASSIFIED_NO_EVENT_GAP");
        assert_eq!(state.missed_observation_windows, 1);
        for (index, scale) in state.scales.iter().enumerate() {
            assert_eq!(scale.observations, observations_before[index] + 1);
            assert!(scale.gap_confidence_multiplier < 1.0);
            assert!(scale.confidence < confidence_before[index]);
        }
    }

    #[test]
    fn outcomes_are_not_available_before_their_completion_timestamp() {
        let mut scale=TemporalScaleLearner::new("short", &TemporalCalibrationState::default());
        assert!(scale.record_outcome(true,100,100).is_err());
        assert!(scale.record_outcome(true,101,100).is_ok());
        assert_eq!(scale.successful_outcomes,1);
    }
    #[test]
    fn observed_strength_decay_expires_edge_without_elapsed_time_timer() {
        let (first, decision) = fixture(300_000, 0.9);
        let state = advance_edge(None, &first, &decision, 0.5).unwrap();
        let (next, mut weakening) = fixture(600_000, 0.1);
        weakening.action = "neutral".into();
        let expired = advance_edge(Some(state), &next, &weakening, 0.5).unwrap();
        assert_eq!(expired.lifecycle_status, "EXPIRED");
        assert_eq!(expired.expired_at_ms, Some(600_000));
        assert!(!expired.execution_eligible(600_000));
    }

    #[test]
    fn missing_feature_coverage_does_not_masquerade_as_edge_expiry() {
        let (first, decision) = fixture(300_000, 0.9);
        let state = advance_edge(None, &first, &decision, 0.5).unwrap();
        let (next, mut outage) = fixture(600_000, 0.0);
        outage.coverage = 0.0;
        outage.action = "neutral".into();
        let paused = advance_edge(Some(state), &next, &outage, 0.5).unwrap();
        assert_ne!(paused.lifecycle_status, "EXPIRED");
        assert_eq!(paused.expired_at_ms, None);
    }

    #[test]
    fn originating_temporal_scale_is_part_of_edge_identity() {
        let (first, decision) = fixture(300_000, 0.8);
        let short = advance_edge(None, &first, &decision, 0.5).unwrap();
        let mut long_decision = decision.clone();
        long_decision.temporal.dominant_scale = "long".into();
        let long = advance_edge(None, &first, &long_decision, 0.5).unwrap();
        assert_ne!(short.edge_id, long.edge_id);
        assert_eq!(long.originating_scale, "long");
    }

    #[test]
    fn short_and_long_scales_can_disagree_without_replacing_the_edge() {
        let (first, mut decision) = fixture(300_000, 0.8);
        decision.temporal.scales = vec![
            crate::adaptive_mechanics::AdaptiveTemporalScale {
                name: "short".into(), learning_horizon_windows: 1, observation_horizon_windows: 1,
                decision_horizon_windows: 1, edge_validity_horizon_windows: 1,
            },
            crate::adaptive_mechanics::AdaptiveTemporalScale {
                name: "developing".into(), learning_horizon_windows: 3, observation_horizon_windows: 3,
                decision_horizon_windows: 3, edge_validity_horizon_windows: 3,
            },
            crate::adaptive_mechanics::AdaptiveTemporalScale {
                name: "long".into(), learning_horizon_windows: 9, observation_horizon_windows: 9,
                decision_horizon_windows: 9, edge_validity_horizon_windows: 9,
            },
        ];
        let mut state = advance_edge(None, &first, &decision, 0.5).unwrap();
        for window in 1..9 {
            let (snapshot, mut next) = fixture(300_000 + window * 300_000, 0.8);
            next.temporal.scales = decision.temporal.scales.clone();
            state = advance_edge(Some(state), &snapshot, &next, 0.5).unwrap();
        }
        let (snapshot, mut reversal) = fixture(3_000_000, -0.2);
        reversal.action = "neutral".into();
        reversal.temporal.scales = decision.temporal.scales.clone();
        let state = advance_edge(Some(state), &snapshot, &reversal, 0.5).unwrap();
        let short = state.scales.iter().find(|scale| scale.name == "short").unwrap();
        let long = state.scales.iter().find(|scale| scale.name == "long").unwrap();
        assert!(short.strength_mean < 0.0);
        assert!(long.strength_mean > 0.0);
        assert!(state.conflicting_scales);
    }

    #[test]
    fn edge_checkpoint_round_trips_and_rejects_duplicate_window_replay() {
        let (snapshot, decision) = fixture(300_000, 0.8);
        let state = advance_edge(None, &snapshot, &decision, 0.5).unwrap();
        let encoded = mongodb::bson::to_document(&state).unwrap();
        let restored: EdgeLifecycleState = mongodb::bson::from_document(encoded).unwrap();
        assert_eq!(restored, state);
        assert!(advance_edge(Some(restored), &snapshot, &decision, 0.5).is_err());
    }

    #[test]
    fn live_and_backtest_use_identical_lifecycle_transition_function() {
        let (snapshot, decision) = fixture(300_000, 0.8);
        let live = advance_edge(None, &snapshot, &decision, 0.5).unwrap();
        let replay = advance_edge_with_calibration(
            None, &snapshot, &decision, 0.5, &TemporalCalibrationState::default(),
        ).unwrap();
        assert_eq!(live, replay);
    }

    #[test]
    fn earlier_edge_checkpoint_versions_migrate_with_safe_defaults() {
        let (snapshot, decision) = fixture(300_000, 0.8);
        let state = advance_edge(None, &snapshot, &decision, 0.5).unwrap();
        let mut document = mongodb::bson::to_document(&state).unwrap();
        document.remove("originating_scale");
        document.remove("conflicting_scales");
        document.remove("supersedes_edge_id");
        document.remove("superseded_transition");
        if let Ok(scales) = document.get_array_mut("scales") {
            for scale in scales {
                if let mongodb::bson::Bson::Document(scale) = scale {
                    scale.remove("effective_horizon_windows");
                    scale.remove("gap_confidence_multiplier");
                }
            }
        }
        let restored: EdgeLifecycleState = mongodb::bson::from_document(document).unwrap();
        assert_eq!(restored.originating_scale, "");
        assert!(!restored.conflicting_scales);
        assert!(restored.supersedes_edge_id.is_none());
        assert!(restored.scales.iter().all(|scale| scale.effective_horizon_windows == 0));
        assert!(restored.scales.iter().all(|scale| scale.gap_confidence_multiplier == 1.0));
    }

}
