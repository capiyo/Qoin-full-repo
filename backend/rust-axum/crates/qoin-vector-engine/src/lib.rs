//! Deterministic, research-stage seven-force vector decision engine.
//!
//! This crate is the authoritative signal calculation used by the live market
//! ingestion path. It emits research signals only: it does not size positions,
//! place orders, or claim profitability. Inputs must be causal and normalized
//! using past-only statistics by the caller.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const OFI_IDX: usize = 0;
pub const OI_IDX: usize = 4;
const INPUT_COUNT: usize = 7;

// Offline V1 objective evaluation and bounded threshold search; never activates a strategy.
pub mod research;
pub use research::{
    evaluate as evaluate_research_loss, optimize_signal_threshold,
    Evaluation as ResearchEvaluation, LabeledObservation, LossConfig, ResearchError,
};

// Causal, independently evaluated research horizons. Consensus is descriptive only.
pub mod market_data;
pub mod multi_horizon;
pub use market_data::{aggregate_horizon, HorizonObservation, MarketEvent};
pub use multi_horizon::{
    evaluate_multi_horizon, Horizon, HorizonConsensus, HorizonInput, HorizonRelationship,
    HorizonSignal, MultiHorizonError, MultiHorizonSignal,
};

// Cross-market feature calculations are separate research projections. They do not
// change the authoritative seven-force V1 decision function or grant execution authority.
pub mod confluence;
pub mod features;
pub mod market_profiles;
pub mod portfolio;

pub use confluence::{calculate_confluence, ConfluenceConfig, ConfluenceResult, PairInteraction};
pub use features::{
    calculate_basis, calculate_event_intensity, calculate_feature_vector, calculate_fibonacci,
    calculate_funding_pressure, calculate_fvg, calculate_fvg_scaled, calculate_gex,
    calculate_liquidation_pressure, calculate_liquidity_stress, calculate_ofi,
    calculate_open_interest_pressure, calculate_open_interest_pressure_scaled,
    calculate_price_momentum, calculate_value_area, calculate_value_area_position,
    calculate_volatility, calculate_volatility_scaled, Candle, ConfirmedSwing, FeatureInputs,
    FeaturePoint, MarketFeatureVector, MarketKind, OptionExposure, SwingDirection, ValueArea,
    VolumeAtPrice,
};
pub use market_profiles::{
    all_market_variables, evaluate_market_snapshot, evaluate_market_snapshot_with_variables,
    profile_variables, MarketMechanicsConfig, MarketMechanicsDecision, MarketMechanicsError,
    MarketMechanicsSnapshot, MarketProfile, VariableDefinition, VariableObservation,
    MAX_MARKET_MECHANICS_VARIABLES,
};
pub use portfolio::{
    calculate_correlation_matrix, calculate_covariance_matrix, calculate_portfolio_metrics,
    calculate_portfolio_returns, PortfolioMetrics,
};

pub const FEATURE_NAMES: [&str; 7] = [
    "order_flow_imbalance",
    "liquidity_imbalance",
    "volatility",
    "funding_pressure",
    "open_interest_change",
    "liquidation_pressure",
    "basis",
];

const DIRECTIONAL_WEIGHTS: [f64; 7] = [0.30, 0.18, 0.0, -0.10, 0.0, 0.12, -0.08];

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct ForceObservation {
    pub ofi: f64,
    pub liquidity: f64,
    pub volatility: f64,
    pub funding: f64,
    pub open_interest_change: f64,
    pub liquidation_pressure: f64,
    pub basis: f64,
    /// Current best-bid/ask spread in basis points. Missing spread always
    /// causes an abstention; it is not silently treated as a liquid market.
    #[serde(default)]
    pub spread_bps: Option<f64>,
    /// Age of the quote used for the spread, in milliseconds.
    #[serde(default)]
    pub spread_age_ms: Option<i64>,
}

impl ForceObservation {
    /// Build the canonical seven-force input from causal rolling market state.
    ///
    /// Both live ingestion and historical replay must call this function so
    /// feature scaling and quote-freshness semantics cannot drift between
    /// research and forward execution.
    // This constructor mirrors the complete canonical market-state schema; grouping
    // these inputs would create a second transport shape for the same seven forces.
    #[allow(clippy::too_many_arguments)]
    pub fn from_rolling_market_state(
        ofi: f64,
        liquidity: f64,
        ewma_abs_return: f64,
        funding_rate: Option<f64>,
        open_interest_change: f64,
        liquidation_pressure: f64,
        basis_bps: Option<f64>,
        spread_bps: Option<f64>,
        spread_age_ms: Option<i64>,
    ) -> Self {
        Self {
            ofi,
            liquidity,
            volatility: ewma_abs_return / 0.01,
            funding: funding_rate.unwrap_or(0.0) * 100.0,
            open_interest_change: open_interest_change * 100.0,
            liquidation_pressure: liquidation_pressure / 10.0,
            basis: basis_bps.map(|basis| basis / 25.0).unwrap_or(0.0),
            spread_bps,
            spread_age_ms,
        }
    }

    pub fn values(self) -> [f64; INPUT_COUNT] {
        [
            self.ofi,
            self.liquidity,
            self.volatility,
            self.funding,
            self.open_interest_change,
            self.liquidation_pressure,
            self.basis,
        ]
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Decision {
    Buy,
    Sell,
    Close,
    Wait,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EngineConfig {
    pub signal_threshold: f64,
    pub input_clip: f64,
    pub score_clip: f64,
    pub top_k: usize,
    pub min_alignment: f64,
    pub max_angle_radians: f64,
    pub volatility_dampener: f64,
    pub interaction_coefficient: f64,
    pub max_spread_bps: f64,
    pub max_spread_age_ms: i64,
}

impl EngineConfig {
    /// Stable FNV-1a identity for the exact runtime configuration.
    /// This is a deterministic checksum, not a cryptographic authenticator.
    pub fn fingerprint(&self) -> u64 {
        let mut hash = 0xcbf29ce484222325_u64;
        let mut feed = |byte: u8| {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x100000001b3);
        };
        for value in [
            self.signal_threshold,
            self.input_clip,
            self.score_clip,
            self.min_alignment,
            self.max_angle_radians,
            self.volatility_dampener,
            self.interaction_coefficient,
            self.max_spread_bps,
        ] {
            for byte in value.to_bits().to_le_bytes() {
                feed(byte);
            }
        }
        for byte in (self.top_k as u64).to_le_bytes() {
            feed(byte);
        }
        for byte in self.max_spread_age_ms.to_le_bytes() {
            feed(byte);
        }
        hash
    }
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            signal_threshold: 0.65,
            input_clip: 3.0,
            score_clip: 1.0,
            // All seven forces participate in every authoritative decision.
            top_k: 7,
            min_alignment: 0.15,
            max_angle_radians: 1.42,
            volatility_dampener: 0.15,
            interaction_coefficient: 0.025,
            max_spread_bps: 25.0,
            max_spread_age_ms: 30_000,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FeatureTrace {
    pub name: String,
    pub raw_value: f64,
    pub transform: String,
    pub scale: f64,
    pub normalized_value: f64,
    pub clamped_value: f64,
    pub selected: bool,
    pub attended_value: f64,
    pub bullish_weight: f64,
    pub bearish_weight: f64,
    pub bullish_weighted_term: f64,
    pub bearish_weighted_term: f64,
    pub directional_weight: f64,
    pub directional_contribution: f64,
    pub interaction_contribution: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DecisionDiagnostics {
    pub spread_present: bool,
    pub spread_within_limit: bool,
    pub spread_fresh: bool,
    pub alignment_passed: bool,
    pub magnitude_passed: bool,
    pub angle_passed: bool,
    pub active_force_count: usize,
    pub spread_limit_bps: f64,
    pub signal_threshold: f64,
    pub alignment_threshold: f64,
    pub angle_limit_radians: f64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RejectReason {
    SpreadMissingOrWide,
    SpreadStale,
    LowMagnitude,
    Misaligned,
    Both,
    FlatVector,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Signal {
    pub decision: Decision,
    pub action: String,
    pub score: f64,
    pub alignment: f64,
    pub angle_radians: f64,
    pub angle_degrees: f64,
    pub active_force_count: usize,
    #[serde(default)]
    pub strategy_version: String,
    #[serde(default)]
    pub config_fingerprint: String,
    #[serde(default)]
    pub reject_reason: Option<RejectReason>,
    pub rationale: String,
    pub feature_names: Vec<String>,
    pub raw_inputs: BTreeMap<String, f64>,
    pub features: BTreeMap<String, f64>,
    pub attention: Vec<Vec<f64>>,
    /// Explicit Attend alias for the row-normalized feature interaction matrix.
    #[serde(default)]
    pub attend: Vec<Vec<f64>>,
    /// Positive and negative pre-dampening pressure totals, including the interaction term.
    #[serde(default)]
    pub pulse: [f64; 2],
    pub attended_features: Vec<f64>,
    pub feature_trace: Vec<FeatureTrace>,
    /// Positive and negative directional score components, respectively.
    pub decision_vector: [f64; 2],
    pub magnitude: f64,
    pub interaction_contribution: f64,
    pub diagnostics: DecisionDiagnostics,
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum EngineError {
    #[error("all observations must be finite")]
    NonFiniteInput,
    #[error("invalid engine configuration")]
    InvalidConfig,
}

fn valid_config(config: &EngineConfig) -> bool {
    config.signal_threshold.is_finite()
        && config.input_clip.is_finite()
        && config.score_clip.is_finite()
        && config.min_alignment.is_finite()
        && config.max_angle_radians.is_finite()
        && config.volatility_dampener.is_finite()
        && config.interaction_coefficient.is_finite()
        && config.max_spread_bps.is_finite()
        && config.max_spread_age_ms > 0
        && config.signal_threshold > 0.0
        && config.input_clip > 0.0
        && config.score_clip > 0.0
        && config.score_clip <= 1.0
        && (1..=INPUT_COUNT).contains(&config.top_k)
        && (-1.0..=1.0).contains(&config.min_alignment)
        && (0.0..=std::f64::consts::PI).contains(&config.max_angle_radians)
        && config.volatility_dampener >= 0.0
        && config.interaction_coefficient.abs() <= 0.25
        && config.max_spread_bps > 0.0
}

fn softmax(values: &[f64]) -> Vec<f64> {
    let max_value = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let exps: Vec<f64> = values.iter().map(|v| (v - max_value).exp()).collect();
    let sum: f64 = exps.iter().sum();
    if !sum.is_finite() || sum <= 0.0 {
        return vec![1.0 / values.len() as f64; values.len()];
    }
    exps.into_iter().map(|v| v / sum).collect()
}

/// Evaluate one causally-normalized seven-force observation.
pub fn decide(
    input: ForceObservation,
    config: &EngineConfig,
    has_open_position: bool,
) -> Result<Signal, EngineError> {
    let raw = input.values();
    if raw.iter().any(|v| !v.is_finite())
        || input.spread_bps.is_some_and(|v| !v.is_finite() || v < 0.0)
        || input.spread_age_ms.is_some_and(|age| age < 0)
    {
        return Err(EngineError::NonFiniteInput);
    }
    if !valid_config(config) {
        return Err(EngineError::InvalidConfig);
    }

    // Clip before attention so a single corrupt/outlier observation cannot
    // dominate the matrix or overflow its exponentials.
    let clipped = raw.map(|value| value.clamp(-config.input_clip, config.input_clip));
    let mut attention = vec![vec![0.0; FEATURE_NAMES.len()]; FEATURE_NAMES.len()];
    let mut attended = vec![0.0; FEATURE_NAMES.len()];
    for row in 0..FEATURE_NAMES.len() {
        let scores: Vec<f64> = (0..FEATURE_NAMES.len())
            .map(|column| clipped[row] * clipped[column])
            .collect();
        attention[row] = softmax(&scores);
        attended[row] = clipped[row]
            + (0..FEATURE_NAMES.len())
                .map(|column| attention[row][column] * clipped[column])
                .sum::<f64>();
    }

    // Pareto-style top-k selection is applied to attended force magnitudes.
    // It is a deterministic heuristic, not a learned Pareto frontier.
    let mut rank: Vec<(usize, f64)> = attended
        .iter()
        .enumerate()
        .map(|(index, value)| (index, value.abs()))
        .collect();
    rank.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let mut selected = [false; 7];
    for (index, magnitude) in rank.into_iter().take(config.top_k) {
        if magnitude > 0.0 {
            selected[index] = true;
        }
    }
    for index in 0..FEATURE_NAMES.len() {
        if !selected[index] {
            attended[index] = 0.0;
        }
    }

    let active_force_count = selected.iter().filter(|selected| **selected).count();
    // Keep the Attend output immutable for attribution. The OFI×OI interaction
    // is a separate pressure term, not a second contribution hidden in the OFI blade.
    let attended_before_interaction = attended.clone();
    let interaction = (config.interaction_coefficient * attended[OFI_IDX] * attended[OI_IDX].abs())
        .clamp(-0.25, 0.25);
    // Convert the interaction into OFI-equivalent input so the same effective
    // vector continues to drive score, cosine alignment and angle gates.
    attended[OFI_IDX] += interaction / DIRECTIONAL_WEIGHTS[OFI_IDX];
    let pressure_blades: Vec<f64> = (0..FEATURE_NAMES.len())
        .map(|index| attended_before_interaction[index] * DIRECTIONAL_WEIGHTS[index])
        .collect();
    let pulse = [
        pressure_blades
            .iter()
            .map(|value| value.max(0.0))
            .sum::<f64>()
            + interaction.max(0.0),
        pressure_blades
            .iter()
            .map(|value| (-value).max(0.0))
            .sum::<f64>()
            + (-interaction).max(0.0),
    ];
    let directional = pressure_blades.iter().sum::<f64>() + interaction;
    let dampener = 1.0 / (1.0 + attended[2].abs() * config.volatility_dampener);
    let score = (directional * dampener).clamp(-config.score_clip, config.score_clip);

    let observed_norm = attended
        .iter()
        .map(|value| value * value)
        .sum::<f64>()
        .sqrt();
    let template_norm = DIRECTIONAL_WEIGHTS
        .iter()
        .map(|value| value * value)
        .sum::<f64>()
        .sqrt();
    let dot = (0..FEATURE_NAMES.len())
        .map(|index| attended[index] * DIRECTIONAL_WEIGHTS[index])
        .sum::<f64>();
    let alignment = if observed_norm <= f64::EPSILON || template_norm <= f64::EPSILON {
        0.0
    } else {
        (dot / (observed_norm * template_norm)).clamp(-1.0, 1.0)
    };
    let angle_radians = alignment.acos();
    let spread_within_limit = input
        .spread_bps
        .is_some_and(|spread| spread <= config.max_spread_bps);
    let spread_fresh = input
        .spread_age_ms
        .is_some_and(|age| age <= config.max_spread_age_ms);
    let market_quality_ok = spread_within_limit && spread_fresh;
    let alignment_passed = alignment.abs() >= config.min_alignment;
    let magnitude_passed = score.abs() >= config.signal_threshold;
    let angle_passed = if score >= 0.0 {
        angle_radians <= config.max_angle_radians
    } else {
        (std::f64::consts::PI - angle_radians) <= config.max_angle_radians
    };

    let decision = if !market_quality_ok {
        Decision::Wait
    } else if magnitude_passed && alignment_passed && angle_passed && score > 0.0 {
        Decision::Buy
    } else if magnitude_passed && alignment_passed && angle_passed && score < 0.0 {
        Decision::Sell
    } else if has_open_position {
        Decision::Close
    } else {
        Decision::Wait
    };
    let action = match decision {
        Decision::Buy => "buy",
        Decision::Sell => "sell",
        Decision::Close => "close",
        Decision::Wait => "wait",
    }
    .to_owned();
    let flat_vector = observed_norm <= f64::EPSILON;
    let directional_alignment_passed = alignment_passed && angle_passed;
    let reject_reason = match decision {
        Decision::Buy | Decision::Sell => None,
        Decision::Close | Decision::Wait if !spread_within_limit => {
            Some(RejectReason::SpreadMissingOrWide)
        }
        Decision::Close | Decision::Wait if !spread_fresh => Some(RejectReason::SpreadStale),
        Decision::Close | Decision::Wait if flat_vector => Some(RejectReason::FlatVector),
        Decision::Close | Decision::Wait => {
            match (magnitude_passed, directional_alignment_passed) {
                (false, false) => Some(RejectReason::Both),
                (false, true) => Some(RejectReason::LowMagnitude),
                (true, false) => Some(RejectReason::Misaligned),
                (true, true) => Some(RejectReason::LowMagnitude),
            }
        }
    };
    let rejection_detail = match reject_reason {
        Some(RejectReason::SpreadMissingOrWide) => {
            "current spread is missing or exceeds the configured liquidity limit"
        }
        Some(RejectReason::SpreadStale) => "the quote used for the spread is missing or stale",
        Some(RejectReason::FlatVector) => "effective directional vector is flat",
        Some(RejectReason::LowMagnitude) => {
            "directional force magnitude is below the configured threshold"
        }
        Some(RejectReason::Misaligned) => {
            "effective force vector does not converge with the directional template"
        }
        Some(RejectReason::Both) => "directional magnitude and alignment gates both failed",
        None => "seven-force vector passed spread, magnitude and angular gates",
    };
    let rationale = if decision == Decision::Close {
        format!("CLOSE: existing-position handling requested a close; {rejection_detail}")
    } else if reject_reason.is_some() {
        format!("WAIT: {rejection_detail}")
    } else {
        "Research signal: seven-force vector passed spread, magnitude and angular gates; independent portfolio risk checks remain mandatory".to_owned()
    };

    let features = FEATURE_NAMES
        .iter()
        .enumerate()
        .map(|(index, name)| ((*name).to_owned(), clipped[index]))
        .collect::<BTreeMap<_, _>>();
    let raw_inputs = FEATURE_NAMES
        .iter()
        .enumerate()
        .map(|(index, name)| ((*name).to_owned(), raw[index]))
        .collect::<BTreeMap<_, _>>();
    let feature_trace = FEATURE_NAMES
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let (transform, scale) = match *name {
                "order_flow_imbalance" => ("identity_clip", 1.0),
                "liquidity_imbalance" => ("bid_ask_depth_imbalance", 1.0),
                "volatility" => ("ewma_abs_return_div_0_01", 0.01),
                "funding_pressure" => ("funding_rate_times_100", 100.0),
                "open_interest_change" => ("relative_change_times_100", 100.0),
                "liquidation_pressure" => ("signed_count_div_10", 10.0),
                "basis" => ("basis_bps_div_25", 25.0),
                _ => ("identity", 1.0),
            };
            FeatureTrace {
                name: (*name).to_owned(),
                raw_value: raw[index],
                transform: transform.to_owned(),
                scale,
                normalized_value: raw[index],
                clamped_value: clipped[index],
                selected: selected[index],
                attended_value: attended_before_interaction[index],
                bullish_weight: DIRECTIONAL_WEIGHTS[index],
                bearish_weight: -DIRECTIONAL_WEIGHTS[index],
                bullish_weighted_term: pressure_blades[index].max(0.0),
                bearish_weighted_term: (-pressure_blades[index]).max(0.0),
                directional_weight: DIRECTIONAL_WEIGHTS[index],
                directional_contribution: pressure_blades[index],
                interaction_contribution: if index == OFI_IDX { interaction } else { 0.0 },
            }
        })
        .collect();

    Ok(Signal {
        decision,
        action,
        score,
        alignment,
        angle_radians,
        angle_degrees: angle_radians.to_degrees(),
        active_force_count,
        strategy_version: String::new(),
        config_fingerprint: format!("{:016x}", config.fingerprint()),
        reject_reason,
        rationale,
        feature_names: FEATURE_NAMES
            .iter()
            .map(|name| (*name).to_owned())
            .collect(),
        raw_inputs,
        features,
        attend: attention.clone(),
        attention,
        pulse,
        attended_features: attended.to_vec(),
        feature_trace,
        decision_vector: [score.max(0.0), (-score).max(0.0)],
        magnitude: score.abs(),
        interaction_contribution: interaction,
        diagnostics: DecisionDiagnostics {
            spread_present: input.spread_bps.is_some(),
            spread_within_limit,
            spread_fresh,
            alignment_passed,
            magnitude_passed,
            angle_passed,
            active_force_count,
            spread_limit_bps: config.max_spread_bps,
            signal_threshold: config.signal_threshold,
            alignment_threshold: config.min_alignment,
            angle_limit_radians: config.max_angle_radians,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> ForceObservation {
        ForceObservation {
            ofi: 2.0,
            liquidity: 1.0,
            volatility: 0.2,
            funding: -0.5,
            open_interest_change: 1.0,
            liquidation_pressure: 0.5,
            basis: 0.0,
            spread_bps: Some(2.0),
            spread_age_ms: Some(0),
        }
    }

    #[test]
    fn attend_and_pulse_expose_nonduplicated_pressure_attribution() {
        let signal = decide(sample(), &EngineConfig::default(), false).unwrap();
        assert_eq!(signal.attend, signal.attention);
        assert_eq!(signal.pulse[0], signal.pulse[0].max(0.0));
        assert_eq!(signal.pulse[1], signal.pulse[1].max(0.0));

        let blade_total = signal
            .feature_trace
            .iter()
            .map(|trace| trace.directional_contribution)
            .sum::<f64>();
        let interaction = signal.interaction_contribution;
        let net_pressure = signal.pulse[0] - signal.pulse[1];
        assert!((net_pressure - (blade_total + interaction)).abs() < 1e-10);

        let traced_interaction = signal
            .feature_trace
            .iter()
            .map(|trace| trace.interaction_contribution)
            .sum::<f64>();
        assert!((traced_interaction - interaction).abs() < 1e-12);
        assert!(
            (signal.feature_trace[OFI_IDX].directional_contribution
                - signal.feature_trace[OFI_IDX].attended_value * DIRECTIONAL_WEIGHTS[OFI_IDX])
                .abs()
                < 1e-12
        );
    }

    #[test]
    fn strong_positive_force_produces_buy() {
        assert_eq!(
            decide(sample(), &EngineConfig::default(), false)
                .unwrap()
                .decision,
            Decision::Buy
        );
    }

    #[test]
    fn every_nonzero_force_contributes_under_the_default_configuration() {
        let mut input = sample();
        // Keep the net score below score_clip so the dampener comparison is observable.
        input.ofi = 0.4;
        input.liquidity = 0.2;
        input.volatility = 0.04;
        input.funding = -0.1;
        input.open_interest_change = 0.2;
        input.liquidation_pressure = 0.1;
        input.basis = 0.08;
        let result = decide(input, &EngineConfig::default(), false).unwrap();

        assert_eq!(result.active_force_count, 7);
        assert_eq!(result.feature_trace.len(), 7);
        assert!(result.feature_trace.iter().all(|trace| trace.selected));
        assert!(result
            .feature_trace
            .iter()
            .all(|trace| trace.attended_value.abs() > f64::EPSILON));

        // Volatility is a collective dampener and open interest feeds the
        // OFI×OI interaction; neither is represented by a direct blade weight.
        let mut without_volatility = input;
        without_volatility.volatility = 0.0;
        let volatility_removed =
            decide(without_volatility, &EngineConfig::default(), false).unwrap();
        assert!((result.score - volatility_removed.score).abs() > f64::EPSILON);

        let mut without_open_interest = input;
        without_open_interest.open_interest_change = 0.0;
        let open_interest_removed =
            decide(without_open_interest, &EngineConfig::default(), false).unwrap();
        assert!(
            (result.interaction_contribution - open_interest_removed.interaction_contribution)
                .abs()
                > f64::EPSILON
        );
    }

    #[test]
    fn weak_signal_without_position_waits() {
        let input = ForceObservation {
            ofi: 0.0,
            liquidity: 0.0,
            volatility: 0.0,
            funding: 0.0,
            open_interest_change: 0.0,
            liquidation_pressure: 0.0,
            basis: 0.0,
            spread_bps: Some(1.0),
            spread_age_ms: Some(0),
        };
        let result = decide(input, &EngineConfig::default(), false).unwrap();
        assert_eq!(result.decision, Decision::Wait);
        assert_eq!(result.active_force_count, 0);
    }

    #[test]
    fn missing_or_wide_spread_always_abstains() {
        let mut input = sample();
        input.spread_bps = None;
        assert_eq!(
            decide(input, &EngineConfig::default(), false)
                .unwrap()
                .decision,
            Decision::Wait
        );
        input.spread_bps = Some(30.0);
        assert_eq!(
            decide(input, &EngineConfig::default(), false)
                .unwrap()
                .decision,
            Decision::Wait
        );
        input.spread_bps = Some(2.0);
        input.spread_age_ms = Some(30_001);
        let stale = decide(input, &EngineConfig::default(), false).unwrap();
        assert_eq!(stale.decision, Decision::Wait);
        assert!(!stale.diagnostics.spread_fresh);
    }

    #[test]
    fn non_finite_values_are_rejected() {
        let mut input = sample();
        input.ofi = f64::NAN;
        assert_eq!(
            decide(input, &EngineConfig::default(), false).unwrap_err(),
            EngineError::NonFiniteInput
        );
    }

    #[test]
    fn strong_negative_force_produces_sell() {
        let input = ForceObservation {
            ofi: -2.0,
            liquidity: -1.0,
            volatility: 0.2,
            funding: 0.5,
            open_interest_change: -1.0,
            liquidation_pressure: -0.5,
            basis: 0.0,
            spread_bps: Some(2.0),
            spread_age_ms: Some(0),
        };
        let result = decide(input, &EngineConfig::default(), false).unwrap();
        assert_eq!(result.decision, Decision::Sell);
    }

    #[test]
    fn invalid_top_k_is_rejected() {
        let config = EngineConfig {
            top_k: 0,
            ..EngineConfig::default()
        };
        assert_eq!(
            decide(sample(), &config, false).unwrap_err(),
            EngineError::InvalidConfig
        );
    }

    #[test]
    fn attention_rows_sum_to_one_and_matrix_is_seven_by_seven() {
        let result = decide(sample(), &EngineConfig::default(), false).unwrap();
        assert_eq!(result.attention.len(), 7);
        for row in result.attention {
            assert_eq!(row.len(), 7);
            assert!((row.iter().sum::<f64>() - 1.0).abs() < 1e-9);
            assert!(row
                .iter()
                .all(|weight| *weight >= 0.0 && weight.is_finite()));
        }
    }

    #[test]
    fn output_exposes_reproducible_feature_and_selection_ledger() {
        let result = decide(sample(), &EngineConfig::default(), false).unwrap();
        assert_eq!(result.feature_trace.len(), 7);
        assert_eq!(result.features.len(), 7);
        assert_eq!(result.feature_trace[0].raw_value, 2.0);
        assert_eq!(result.feature_trace[0].directional_weight, 0.30);
        assert_eq!(
            result.config_fingerprint,
            format!("{:016x}", EngineConfig::default().fingerprint())
        );
        assert_eq!(result.decision_vector[0], result.score.max(0.0));
    }
}

#[cfg(test)]
mod deterministic_audit_tests {
    use super::{
        decide, Decision, EngineConfig, EngineError, ForceObservation, RejectReason,
        DIRECTIONAL_WEIGHTS, OFI_IDX,
    };

    fn valid_spread() -> (Option<f64>, Option<i64>) {
        (Some(1.0), Some(100))
    }
    fn sample_observation() -> ForceObservation {
        ForceObservation {
            ofi: 0.8,
            liquidity: 0.7,
            volatility: 0.1,
            funding: 0.2,
            open_interest_change: 0.5,
            liquidation_pressure: 0.1,
            basis: 0.1,
            spread_bps: Some(1.0),
            spread_age_ms: Some(100),
        }
    }

    #[test]
    fn canonical_market_state_mapping_is_shared_and_preserves_missing_data() {
        let observation = ForceObservation::from_rolling_market_state(
            0.4,
            -0.2,
            0.005,
            Some(0.0015),
            0.03,
            2.0,
            Some(12.5),
            Some(3.0),
            Some(250),
        );
        assert_eq!(observation.ofi, 0.4);
        assert_eq!(observation.liquidity, -0.2);
        assert_eq!(observation.volatility, 0.5);
        assert_eq!(observation.funding, 0.15);
        assert_eq!(observation.open_interest_change, 3.0);
        assert_eq!(observation.liquidation_pressure, 0.2);
        assert_eq!(observation.basis, 0.5);
        assert_eq!(observation.spread_bps, Some(3.0));
        assert_eq!(observation.spread_age_ms, Some(250));

        let unavailable = ForceObservation::from_rolling_market_state(
            0.0, 0.0, 0.0, None, 0.0, 0.0, None, None, None,
        );
        assert_eq!(unavailable.funding, 0.0);
        assert_eq!(unavailable.basis, 0.0);
        assert_eq!(unavailable.spread_bps, None);
        assert_eq!(unavailable.spread_age_ms, None);
    }

    #[test]
    fn non_finite_rolling_state_is_rejected_by_the_authoritative_decision_path() {
        let observation = ForceObservation::from_rolling_market_state(
            f64::NAN,
            0.0,
            0.0,
            None,
            0.0,
            0.0,
            None,
            Some(1.0),
            Some(10),
        );
        assert_eq!(
            decide(observation, &EngineConfig::default(), false).unwrap_err(),
            EngineError::NonFiniteInput
        );
    }

    #[test]
    fn config_fingerprint_is_stable_and_content_bound() {
        let baseline = EngineConfig::default();
        assert_eq!(
            baseline.fingerprint(),
            EngineConfig::default().fingerprint()
        );
        let mut changed_threshold = baseline.clone();
        changed_threshold.signal_threshold += 0.01;
        assert_ne!(baseline.fingerprint(), changed_threshold.fingerprint());
        let mut changed_gate = baseline;
        changed_gate.max_spread_age_ms += 1;
        assert_ne!(
            changed_gate.fingerprint(),
            EngineConfig::default().fingerprint()
        );
    }

    #[test]
    fn flat_vector_has_a_structured_rejection_reason() {
        let (spread_bps, spread_age_ms) = valid_spread();
        let signal = decide(
            ForceObservation {
                ofi: 0.0,
                liquidity: 0.0,
                volatility: 0.0,
                funding: 0.0,
                open_interest_change: 0.0,
                liquidation_pressure: 0.0,
                basis: 0.0,
                spread_bps,
                spread_age_ms,
            },
            &EngineConfig::default(),
            false,
        )
        .unwrap();
        assert_eq!(signal.decision, Decision::Wait);
        assert_eq!(signal.reject_reason, Some(RejectReason::FlatVector));
        let close = decide(
            ForceObservation {
                ofi: 0.0,
                liquidity: 0.0,
                volatility: 0.0,
                funding: 0.0,
                open_interest_change: 0.0,
                liquidation_pressure: 0.0,
                basis: 0.0,
                spread_bps,
                spread_age_ms,
            },
            &EngineConfig::default(),
            true,
        )
        .unwrap();
        assert_eq!(close.decision, Decision::Close);
        assert!(close.rationale.starts_with("CLOSE:"));
    }

    #[test]
    fn spread_rejections_are_machine_readable() {
        let missing = decide(
            ForceObservation {
                spread_bps: None,
                ..sample_observation()
            },
            &EngineConfig::default(),
            false,
        )
        .unwrap();
        assert_eq!(
            missing.reject_reason,
            Some(RejectReason::SpreadMissingOrWide)
        );
        let stale = decide(
            ForceObservation {
                spread_age_ms: Some(60_000),
                ..sample_observation()
            },
            &EngineConfig::default(),
            false,
        )
        .unwrap();
        assert_eq!(stale.reject_reason, Some(RejectReason::SpreadStale));
    }

    #[test]
    fn interaction_is_included_in_the_same_vector_used_for_alignment() {
        let signal = decide(
            ForceObservation {
                ofi: 1.0,
                liquidity: 0.4,
                volatility: 0.2,
                funding: 0.1,
                open_interest_change: 1.0,
                liquidation_pressure: 0.2,
                basis: 0.1,
                spread_bps: Some(1.0),
                spread_age_ms: Some(100),
            },
            &EngineConfig::default(),
            false,
        )
        .unwrap();
        let attended = signal.attended_features;
        let dot: f64 = attended
            .iter()
            .zip(DIRECTIONAL_WEIGHTS.iter())
            .map(|(value, weight)| value * weight)
            .sum();
        let observed_norm = attended
            .iter()
            .map(|value| value * value)
            .sum::<f64>()
            .sqrt();
        let template_norm = DIRECTIONAL_WEIGHTS
            .iter()
            .map(|value| value * value)
            .sum::<f64>()
            .sqrt();
        let expected = if observed_norm <= f64::EPSILON {
            0.0
        } else {
            dot / (observed_norm * template_norm)
        };
        assert!((signal.alignment - expected).abs() < 1e-12);
        assert_ne!(signal.feature_trace[OFI_IDX].interaction_contribution, 0.0);
        assert_eq!(signal.feature_trace[4].interaction_contribution, 0.0);
    }
}
