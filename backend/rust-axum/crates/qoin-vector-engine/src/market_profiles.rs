//! Market-specific variable profiles and shared dynamically-sized decision kernel.
//!
//! Venue adapters own raw-data extraction and causal normalization. This module
//! accepts only explicitly observed normalized coordinates; missing inputs remain
//! missing and can never be converted to a neutral zero by the caller.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MarketProfile {
    Forex,
    Stocks,
    Derivatives,
    CryptoSpot,
}

/// Bounded maximum for dynamically discovered market-mechanics coordinates.
pub const MAX_MARKET_MECHANICS_VARIABLES: usize = 128;

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
pub struct VariableDefinition {
    pub key: &'static str,
    pub label: &'static str,
    pub feeders: [&'static str; 6],
    /// Research-stage signed directional coefficient; requires walk-forward calibration.
    pub directional_weight: f64,
}

const FOREX: [VariableDefinition; 7] = [
    VariableDefinition {
        key: "order_flow_imbalance",
        label: "Order Flow Imbalance",
        feeders: [
            "Aggressor buy volume",
            "Aggressor sell volume",
            "Signed tick volume",
            "Trade-size imbalance",
            "Quote-side pressure",
            "Cumulative tick delta",
        ],
        directional_weight: 0.22,
    },
    VariableDefinition {
        key: "liquidity_spread",
        label: "Liquidity & Spread",
        feeders: [
            "Bid depth",
            "Ask depth",
            "Bid-ask spread",
            "Spread widening",
            "Quote replenishment",
            "Quote withdrawal",
        ],
        directional_weight: 0.12,
    },
    VariableDefinition {
        key: "realized_volatility",
        label: "Realized Volatility",
        feeders: [
            "EWMA returns",
            "Average true range",
            "Intraday range",
            "Return dispersion",
            "Volatility regime",
            "Volatility shock",
        ],
        directional_weight: 0.00,
    },
    VariableDefinition {
        key: "rate_differential",
        label: "Rate Differential",
        feeders: [
            "Base policy rate",
            "Quote policy rate",
            "Rate spread",
            "Rate-spread change",
            "Short-term yield spread",
            "Forward-rate repricing",
        ],
        directional_weight: 0.18,
    },
    VariableDefinition {
        key: "macro_divergence",
        label: "Macro Divergence",
        feeders: [
            "Inflation surprise gap",
            "Growth surprise gap",
            "Employment surprise gap",
            "Central-bank repricing",
            "Risk sentiment",
            "Macro event shock",
        ],
        directional_weight: 0.16,
    },
    VariableDefinition {
        key: "session_momentum",
        label: "Session Momentum",
        feeders: [
            "Asia session return",
            "London session return",
            "New York session return",
            "Session range expansion",
            "Session overlap flow",
            "Time-of-day liquidity",
        ],
        directional_weight: 0.14,
    },
    VariableDefinition {
        key: "currency_risk_pressure",
        label: "Currency & Risk Pressure",
        feeders: [
            "Currency basket strength",
            "Cross-pair confirmation",
            "Safe-haven demand",
            "Risk-on/risk-off shift",
            "Correlated pair flow",
            "Carry unwind pressure",
        ],
        directional_weight: 0.18,
    },
];

const CRYPTO_SPOT: [VariableDefinition; 2] = [
    VariableDefinition {
        key: "order_flow_imbalance",
        label: "Crypto Spot Order Flow",
        feeders: [
            "Aggressor buy volume",
            "Aggressor sell volume",
            "Signed trade volume",
            "Trade-size imbalance",
            "Cumulative volume delta",
            "Provider trade sequence",
        ],
        directional_weight: 0.22,
    },
    VariableDefinition {
        key: "realized_volatility",
        label: "Realized Volatility",
        feeders: [
            "Trade returns",
            "Mid-price returns",
            "Intraday range",
            "Return dispersion",
            "Volatility regime",
            "Volatility shock",
        ],
        directional_weight: 0.00,
    },
];

const STOCKS: [VariableDefinition; 7] = [
    VariableDefinition {
        key: "equity_order_flow",
        label: "Equity Order Flow",
        feeders: [
            "Aggressor buy volume",
            "Aggressor sell volume",
            "Signed share volume",
            "Trade-size imbalance",
            "Block trade activity",
            "Cumulative volume delta",
        ],
        directional_weight: 0.22,
    },
    VariableDefinition {
        key: "market_depth_liquidity",
        label: "Market Depth & Liquidity",
        feeders: [
            "Bid depth",
            "Ask depth",
            "Quoted spread",
            "Effective spread",
            "Depth replenishment",
            "Liquidity withdrawal",
        ],
        directional_weight: 0.14,
    },
    VariableDefinition {
        key: "realized_volatility",
        label: "Realized Volatility",
        feeders: [
            "EWMA returns",
            "Intraday range",
            "Overnight gap",
            "Return dispersion",
            "Volatility regime",
            "Volatility shock",
        ],
        directional_weight: 0.00,
    },
    VariableDefinition {
        key: "earnings_revisions",
        label: "Earnings & Revisions",
        feeders: [
            "EPS surprise",
            "Revenue surprise",
            "Forward EPS revisions",
            "Guidance revisions",
            "Estimate dispersion",
            "Earnings drift",
        ],
        directional_weight: 0.20,
    },
    VariableDefinition {
        key: "valuation_pressure",
        label: "Valuation Pressure",
        feeders: [
            "Forward P/E deviation",
            "Price-to-sales deviation",
            "Free-cash-flow yield",
            "Valuation percentile",
            "Multiple expansion",
            "Multiple compression",
        ],
        directional_weight: 0.12,
    },
    VariableDefinition {
        key: "sector_relative_strength",
        label: "Sector Relative Strength",
        feeders: [
            "Stock versus sector return",
            "Sector breadth",
            "Industry momentum",
            "Benchmark-relative return",
            "Relative volume",
            "Leadership rotation",
        ],
        directional_weight: 0.16,
    },
    VariableDefinition {
        key: "institutional_short_flow",
        label: "Institutional & Short Flow",
        feeders: [
            "Institutional net flow",
            "ETF creation/redemption",
            "Short interest change",
            "Borrow utilization",
            "Insider transaction flow",
            "Ownership concentration",
        ],
        directional_weight: 0.16,
    },
];

const DERIVATIVES: [VariableDefinition; 7] = [
    VariableDefinition {
        key: "open_interest_change",
        label: "Open Interest Change",
        feeders: [
            "Current open interest",
            "Absolute OI change",
            "Relative OI change",
            "Price-OI divergence",
            "Position build-up",
            "Position reduction",
        ],
        directional_weight: 0.16,
    },
    VariableDefinition {
        key: "funding_pressure",
        label: "Funding Pressure",
        feeders: [
            "Current funding rate",
            "Funding acceleration",
            "Funding persistence",
            "Long-side carry",
            "Short-side carry",
            "Funding divergence",
        ],
        directional_weight: 0.12,
    },
    VariableDefinition {
        key: "liquidation_pressure",
        label: "Liquidation Pressure",
        feeders: [
            "Long liquidations",
            "Short liquidations",
            "Liquidation intensity",
            "Long-side cascade",
            "Short-side cascade",
            "Forced-flow imbalance",
        ],
        directional_weight: 0.18,
    },
    VariableDefinition {
        key: "options_implied_volatility",
        label: "Options Implied Volatility",
        feeders: [
            "At-the-money IV",
            "IV term structure",
            "IV skew",
            "Volatility-of-volatility",
            "IV versus realized vol",
            "Volatility risk premium",
        ],
        directional_weight: 0.00,
    },
    VariableDefinition {
        key: "put_call_pressure",
        label: "Put/Call Pressure",
        feeders: [
            "Put-call volume ratio",
            "Put-call OI ratio",
            "Call-side demand",
            "Put-side demand",
            "25-delta risk reversal",
            "Options volume imbalance",
        ],
        directional_weight: 0.16,
    },
    VariableDefinition {
        key: "futures_basis_carry",
        label: "Futures Basis & Carry",
        feeders: [
            "Spot-futures basis",
            "Annualized basis",
            "Basis change",
            "Calendar spread",
            "Perpetual premium",
            "Cross-venue basis",
        ],
        directional_weight: 0.14,
    },
    VariableDefinition {
        key: "derivative_order_flow",
        label: "Derivative Order Flow",
        feeders: [
            "Aggressor buy volume",
            "Aggressor sell volume",
            "Signed contract volume",
            "Trade-size imbalance",
            "Quote-side pressure",
            "Cumulative volume delta",
        ],
        directional_weight: 0.24,
    },
];

pub fn profile_variables(profile: MarketProfile) -> &'static [VariableDefinition] {
    match profile {
        MarketProfile::Forex => &FOREX,
        MarketProfile::Stocks => &STOCKS,
        MarketProfile::Derivatives => &DERIVATIVES,
        MarketProfile::CryptoSpot => &CRYPTO_SPOT,
    }
}

/// Complete built-in factor catalogue across Forex, equities and derivatives.
/// Shared keys such as realized_volatility appear once; provider adapters still
/// decide which coordinates are genuinely available for a given instrument.
pub fn all_market_variables() -> Vec<VariableDefinition> {
    let mut variables = std::collections::BTreeMap::new();
    for profile in [
        MarketProfile::Forex,
        MarketProfile::Stocks,
        MarketProfile::Derivatives,
        MarketProfile::CryptoSpot,
    ] {
        for definition in profile_variables(profile) {
            variables.entry(definition.key).or_insert(*definition);
        }
    }
    variables.into_values().collect()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VariableObservation {
    pub key: String,
    /// Past-only normalized signed value in [-1, 1]. None means unavailable.
    pub value: Option<f64>,
    /// Reliability of this observation, [0, 1]. Zero means unusable.
    pub quality: f64,
    pub source: Option<String>,
    pub event_time_ms: Option<i64>,
    pub available_at_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MarketMechanicsSnapshot {
    pub profile: MarketProfile,
    pub instrument_id: String,
    pub venue_id: String,
    pub event_time_cutoff_ms: i64,
    pub variables: Vec<VariableObservation>,
    pub spread_bps: Option<f64>,
    pub spread_age_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct MarketMechanicsDecision {
    pub profile: MarketProfile,
    pub instrument_id: String,
    pub decision: &'static str,
    pub score: f64,
    pub alignment: f64,
    pub coverage: f64,
    /// Canonical feature keys; these keys index every parallel feature vector and matrix axis.
    pub feature_names: Vec<String>,
    /// Human-readable labels in exactly the same canonical order as feature_names.
    pub feature_labels: Vec<String>,
    /// Market-profile-weighted directional contribution for each canonical feature key.
    pub directional_contributions: Vec<f64>,
    /// "available" or "unavailable" for each canonical feature key, in canonical order.
    pub availability_statuses: Vec<String>,
    pub attended_features: Vec<f64>,
    pub attention: Vec<Vec<f64>>,
    pub unavailable_features: Vec<String>,
    pub rationale: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct MarketMechanicsConfig {
    pub minimum_coverage: f64,
    pub signal_threshold: f64,
    pub maximum_spread_bps: f64,
    pub maximum_spread_age_ms: i64,
    pub interaction_strength: f64,
}

impl Default for MarketMechanicsConfig {
    fn default() -> Self {
        Self {
            minimum_coverage: 1.0,
            signal_threshold: 0.20,
            maximum_spread_bps: 25.0,
            maximum_spread_age_ms: 30_000,
            interaction_strength: 0.025,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarketMechanicsError {
    InvalidIdentity,
    InvalidTimestamp,
    InvalidConfig,
    InvalidVariableDefinition(String),
    UnknownVariable(String),
    DuplicateVariable(String),
    InvalidObservation(String),
}

impl std::fmt::Display for MarketMechanicsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidIdentity => write!(f, "instrument and venue identifiers are required"),
            Self::InvalidTimestamp => write!(f, "snapshot timestamps are invalid or non-causal"),
            Self::InvalidConfig => write!(f, "market mechanics configuration is invalid"),
            Self::InvalidVariableDefinition(key) => {
                write!(f, "invalid or duplicate market variable definition: {key}")
            }
            Self::UnknownVariable(key) => {
                write!(f, "variable is not part of selected market profile: {key}")
            }
            Self::DuplicateVariable(key) => write!(f, "duplicate market variable: {key}"),
            Self::InvalidObservation(key) => write!(f, "invalid normalized observation: {key}"),
        }
    }
}
impl std::error::Error for MarketMechanicsError {}

fn softmax(values: &[f64]) -> Vec<f64> {
    if values.is_empty() {
        return Vec::new();
    }
    let max = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let exps = values
        .iter()
        .map(|value| (value - max).exp())
        .collect::<Vec<_>>();
    let sum = exps.iter().sum::<f64>();
    if !sum.is_finite() || sum <= 0.0 {
        return vec![1.0 / values.len() as f64; values.len()];
    }
    exps.into_iter().map(|value| value / sum).collect()
}

fn source_is_missing_or_blank(source: Option<&str>) -> bool {
    match source {
        Some(value) => value.trim().is_empty(),
        None => true,
    }
}

/// Shared fully-connected N×N attention and market-profile-specific directional
/// composition. Dimensions are derived from the discovered profile variable slice.
pub fn evaluate_market_snapshot(
    snapshot: &MarketMechanicsSnapshot,
    config: &MarketMechanicsConfig,
) -> Result<MarketMechanicsDecision, MarketMechanicsError> {
    evaluate_market_snapshot_with_variables(snapshot, profile_variables(snapshot.profile), config)
}

/// Evaluate an arbitrary provider-discovered variable universe. This is the
/// extensible kernel used when adapters expose variables beyond the built-in
/// market profile catalogue.
pub fn evaluate_market_snapshot_with_variables(
    snapshot: &MarketMechanicsSnapshot,
    definitions: &[VariableDefinition],
    config: &MarketMechanicsConfig,
) -> Result<MarketMechanicsDecision, MarketMechanicsError> {
    if snapshot.instrument_id.trim().is_empty() || snapshot.venue_id.trim().is_empty() {
        return Err(MarketMechanicsError::InvalidIdentity);
    }
    if snapshot.event_time_cutoff_ms <= 0
        || snapshot.variables.iter().any(|item| {
            item.event_time_ms
                .is_some_and(|time| time <= 0 || time > snapshot.event_time_cutoff_ms)
                || item
                    .available_at_ms
                    .is_some_and(|time| time <= 0 || time > snapshot.event_time_cutoff_ms)
                || item
                    .available_at_ms
                    .is_some_and(|time| time < item.event_time_ms.unwrap_or(0))
                || (item.value.is_some()
                    && (source_is_missing_or_blank(item.source.as_deref())
                        || item.event_time_ms.is_none()
                        || item.available_at_ms.is_none()))
        })
    {
        return Err(MarketMechanicsError::InvalidTimestamp);
    }
    if !config.minimum_coverage.is_finite()
        || !(0.0..=1.0).contains(&config.minimum_coverage)
        || !config.signal_threshold.is_finite()
        || config.signal_threshold <= 0.0
        || !config.maximum_spread_bps.is_finite()
        || config.maximum_spread_bps <= 0.0
        || config.maximum_spread_age_ms <= 0
        || !config.interaction_strength.is_finite()
        || config.interaction_strength.abs() > 0.25
    {
        return Err(MarketMechanicsError::InvalidConfig);
    }

    let variable_count = definitions.len();
    if variable_count == 0 || variable_count > MAX_MARKET_MECHANICS_VARIABLES {
        return Err(MarketMechanicsError::InvalidConfig);
    }
    let mut definition_keys = std::collections::BTreeSet::new();
    for definition in definitions {
        if definition.key.trim().is_empty()
            || definition.label.trim().is_empty()
            || !definition.directional_weight.is_finite()
            || definition.directional_weight.abs() > 1.0
            || !definition_keys.insert(definition.key)
        {
            return Err(MarketMechanicsError::InvalidVariableDefinition(
                definition.key.to_owned(),
            ));
        }
    }
    let mut supplied = std::collections::BTreeMap::new();
    for observation in &snapshot.variables {
        if !definitions
            .iter()
            .any(|definition| definition.key == observation.key)
        {
            return Err(MarketMechanicsError::UnknownVariable(
                observation.key.clone(),
            ));
        }
        if supplied
            .insert(observation.key.as_str(), observation)
            .is_some()
        {
            return Err(MarketMechanicsError::DuplicateVariable(
                observation.key.clone(),
            ));
        }
        if !observation.quality.is_finite()
            || !(0.0..=1.0).contains(&observation.quality)
            || observation
                .value
                .is_some_and(|value| !value.is_finite() || !(-1.0..=1.0).contains(&value))
        {
            return Err(MarketMechanicsError::InvalidObservation(
                observation.key.clone(),
            ));
        }
    }

    let names = definitions
        .iter()
        .map(|item| item.key.to_string())
        .collect::<Vec<_>>();
    let mut values = vec![None; variable_count];
    let mut qualities = vec![0.0; variable_count];
    let mut unavailable = Vec::new();
    for (index, definition) in definitions.iter().enumerate() {
        match supplied.get(definition.key) {
            Some(observation) if observation.value.is_some() && observation.quality > 0.0 => {
                values[index] = observation.value;
                qualities[index] = observation.quality;
            }
            _ => unavailable.push(definition.key.to_string()),
        }
    }
    let observed = values.iter().filter(|value| value.is_some()).count();
    let coverage = observed as f64 / variable_count as f64;

    let mut attention = vec![vec![0.0; variable_count]; variable_count];
    let mut attended = vec![0.0; variable_count];
    if observed > 0 {
        let active_indices = (0..variable_count)
            .filter(|index| values[*index].is_some())
            .collect::<Vec<_>>();
        for row in 0..variable_count {
            let Some(row_value) = values[row] else {
                continue;
            };
            let scores = active_indices
                .iter()
                .map(|column| row_value * values[*column].unwrap_or_default())
                .collect::<Vec<_>>();
            let weights = softmax(&scores);
            for (offset, column) in active_indices.iter().enumerate() {
                attention[row][*column] = weights[offset];
            }
            attended[row] = row_value
                + active_indices
                    .iter()
                    .map(|column| attention[row][*column] * values[*column].unwrap_or_default())
                    .sum::<f64>();
        }
    }

    let weighted = definitions
        .iter()
        .enumerate()
        .map(|(index, definition)| {
            attended[index] * definition.directional_weight * qualities[index]
        })
        .collect::<Vec<_>>();
    let labels = definitions
        .iter()
        .map(|definition| definition.label.to_string())
        .collect::<Vec<_>>();
    let availability_statuses = values
        .iter()
        .map(|value| {
            if value.is_some() {
                "available"
            } else {
                "unavailable"
            }
            .to_string()
        })
        .collect::<Vec<_>>();
    let interaction = config.interaction_strength
        * (0..variable_count)
            .flat_map(|left| (left + 1..variable_count).map(move |right| (left, right)))
            .filter(|(left, right)| values[*left].is_some() && values[*right].is_some())
            .map(|(left, right)| attended[left] * attended[right] * 0.5)
            .sum::<f64>();
    let score = (weighted.iter().sum::<f64>() + interaction).clamp(-1.0, 1.0);
    let observed_norm = attended
        .iter()
        .map(|value| value * value)
        .sum::<f64>()
        .sqrt();
    let weight_norm = definitions
        .iter()
        .map(|item| item.directional_weight.powi(2))
        .sum::<f64>()
        .sqrt();
    let dot = definitions
        .iter()
        .enumerate()
        .map(|(index, item)| attended[index] * item.directional_weight * qualities[index])
        .sum::<f64>();
    let alignment = if observed_norm <= f64::EPSILON || weight_norm <= f64::EPSILON {
        0.0
    } else {
        (dot / (observed_norm * weight_norm)).clamp(-1.0, 1.0)
    };

    let spread_ok = snapshot.spread_bps.is_some_and(|value| {
        value.is_finite() && value >= 0.0 && value <= config.maximum_spread_bps
    }) && snapshot
        .spread_age_ms
        .is_some_and(|age| age >= 0 && age <= config.maximum_spread_age_ms);
    let (decision, rationale) = if coverage < 1.0 || coverage < config.minimum_coverage {
        (
            "WAIT",
            "insufficient observed market-variable coverage; missing sources were not imputed",
        )
    } else if !spread_ok {
        (
            "WAIT",
            "spread evidence is missing, stale, or outside the configured market-quality limit",
        )
    } else if score >= config.signal_threshold && alignment > 0.0 {
        (
            "BUY",
            "market-variable vector passed coverage, spread, score and alignment gates",
        )
    } else if score <= -config.signal_threshold && alignment < 0.0 {
        (
            "SELL",
            "market-variable vector passed coverage, spread, score and alignment gates",
        )
    } else {
        (
            "NEUTRAL",
            "market-variable vector did not clear the directional decision threshold",
        )
    };

    Ok(MarketMechanicsDecision {
        profile: snapshot.profile,
        instrument_id: snapshot.instrument_id.clone(),
        decision,
        score,
        alignment,
        coverage,
        feature_names: names,
        feature_labels: labels,
        directional_contributions: weighted,
        availability_statuses,
        attended_features: attended.to_vec(),
        attention,
        unavailable_features: unavailable,
        rationale: rationale.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(profile: MarketProfile) -> MarketMechanicsSnapshot {
        let definitions = profile_variables(profile);
        MarketMechanicsSnapshot {
            profile,
            instrument_id: "instrument-1".into(),
            venue_id: "test-venue".into(),
            event_time_cutoff_ms: 10_000,
            variables: definitions
                .iter()
                .enumerate()
                .map(|(index, definition)| VariableObservation {
                    key: definition.key.into(),
                    value: Some(if index == 0 { 0.8 } else { 0.2 }),
                    quality: 1.0,
                    source: Some("test".into()),
                    event_time_ms: Some(9_000),
                    available_at_ms: Some(9_100),
                })
                .collect(),
            spread_bps: Some(2.0),
            spread_age_ms: Some(100),
        }
    }

    #[test]
    fn dynamic_kernel_rejects_duplicate_and_oversized_variable_contracts() {
        let duplicate = [
            VariableDefinition {
                key: "duplicate",
                label: "First",
                feeders: ["a", "b", "c", "d", "e", "f"],
                directional_weight: 0.1,
            },
            VariableDefinition {
                key: "duplicate",
                label: "Second",
                feeders: ["a", "b", "c", "d", "e", "f"],
                directional_weight: 0.1,
            },
        ];
        let input = snapshot(MarketProfile::Forex);
        assert!(matches!(
            evaluate_market_snapshot_with_variables(
                &input,
                &duplicate,
                &MarketMechanicsConfig::default()
            ),
            Err(MarketMechanicsError::InvalidVariableDefinition(_))
        ));
        let oversized =
            vec![profile_variables(MarketProfile::Forex)[0]; MAX_MARKET_MECHANICS_VARIABLES + 1];
        assert_eq!(
            evaluate_market_snapshot_with_variables(
                &input,
                &oversized,
                &MarketMechanicsConfig::default()
            ),
            Err(MarketMechanicsError::InvalidConfig)
        );
    }

    #[test]
    fn discovered_variable_universe_expands_attention_beyond_seven_coordinates() {
        let mut definitions = profile_variables(MarketProfile::Forex).to_vec();
        definitions.push(VariableDefinition {
            key: "cross_asset_risk_pressure",
            label: "Cross-Asset Risk Pressure",
            feeders: [
                "equity index flow",
                "bond yield move",
                "credit spread",
                "commodity flow",
                "currency basket",
                "volatility index",
            ],
            directional_weight: 0.11,
        });
        definitions.push(VariableDefinition {
            key: "central_bank_surprise",
            label: "Central Bank Surprise",
            feeders: [
                "policy decision",
                "statement repricing",
                "rate futures",
                "yield curve",
                "forward guidance",
                "swap spread",
            ],
            directional_weight: 0.13,
        });
        let mut input = snapshot(MarketProfile::Forex);
        for definition in definitions.iter().skip(7) {
            input.variables.push(VariableObservation {
                key: definition.key.to_owned(),
                value: Some(0.25),
                quality: 0.9,
                source: Some("provider_adapter:test".into()),
                event_time_ms: Some(9_500),
                available_at_ms: Some(9_600),
            });
        }
        let result = evaluate_market_snapshot_with_variables(
            &input,
            &definitions,
            &MarketMechanicsConfig::default(),
        )
        .unwrap();
        assert_eq!(result.feature_names.len(), 9);
        assert_eq!(result.attention.len(), 9);
        assert!(result.attention.iter().all(|row| row.len() == 9));
        assert_eq!(result.attended_features.len(), 9);
        assert_eq!(result.directional_contributions.len(), 9);
    }

    #[test]
    fn complete_cross_market_catalogue_contains_twenty_unique_factor_definitions() {
        let variables = all_market_variables();
        let keys = variables
            .iter()
            .map(|item| item.key)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(variables.len(), 20);
        assert_eq!(keys.len(), 20);
        assert!(keys.contains("realized_volatility"));
        assert!(keys.contains("rate_differential"));
        assert!(keys.contains("earnings_revisions"));
        assert!(keys.contains("options_implied_volatility"));
    }

    #[test]
    fn each_market_has_its_own_seven_named_variables() {
        let forex = profile_variables(MarketProfile::Forex);
        let stocks = profile_variables(MarketProfile::Stocks);
        let derivatives = profile_variables(MarketProfile::Derivatives);
        assert_eq!(forex.len(), 7);
        assert_eq!(stocks.len(), 7);
        assert_eq!(derivatives.len(), 7);
        assert_ne!(forex[0].key, stocks[0].key);
        assert_eq!(derivatives[0].key, "open_interest_change");
        assert_eq!(derivatives[3].key, "options_implied_volatility");
    }

    #[test]
    fn crypto_spot_profile_uses_observed_trade_flow_and_realized_volatility() {
        let definitions = profile_variables(MarketProfile::CryptoSpot);
        assert_eq!(
            definitions.iter().map(|item| item.key).collect::<Vec<_>>(),
            vec!["order_flow_imbalance", "realized_volatility"]
        );
        let result = evaluate_market_snapshot(
            &snapshot(MarketProfile::CryptoSpot),
            &MarketMechanicsConfig::default(),
        )
        .unwrap();
        assert_eq!(result.attention.len(), 2);
        assert!(result.attention.iter().all(|row| row.len() == 2));
        assert_eq!(
            result.feature_names,
            vec![
                "order_flow_imbalance".to_owned(),
                "realized_volatility".to_owned()
            ]
        );
    }

    #[test]
    fn all_observed_variables_are_connected_in_seven_by_seven_attention() {
        let result = evaluate_market_snapshot(
            &snapshot(MarketProfile::Derivatives),
            &MarketMechanicsConfig::default(),
        )
        .unwrap();
        assert_eq!(result.attention.len(), 7);
        assert!(result
            .attention
            .iter()
            .all(|row| row.len() == 7 && (row.iter().sum::<f64>() - 1.0).abs() < 1e-9));
        assert!(result
            .attention
            .iter()
            .all(|row| row.iter().all(|weight| *weight > 0.0)));
        assert_eq!(result.attended_features.len(), 7);
        assert!(result.attended_features.iter().all(|value| *value > 0.0));
        assert_eq!(result.feature_names.len(), 7);
        assert_eq!(result.feature_labels.len(), 7);
        assert_eq!(result.directional_contributions.len(), 7);
        assert_eq!(result.availability_statuses, vec!["available"; 7]);
        for (index, definition) in profile_variables(MarketProfile::Derivatives)
            .iter()
            .enumerate()
        {
            assert_eq!(result.feature_names[index], definition.key);
            assert_eq!(result.feature_labels[index], definition.label);
        }
    }

    #[test]
    fn missing_variables_remain_missing_and_force_wait_below_coverage() {
        let mut input = snapshot(MarketProfile::Forex);
        input.variables.truncate(3);
        let result = evaluate_market_snapshot(&input, &MarketMechanicsConfig::default()).unwrap();
        assert_eq!(result.decision, "WAIT");
        assert_eq!(result.coverage, 3.0 / 7.0);
        assert_eq!(result.unavailable_features.len(), 4);
        assert_eq!(result.availability_statuses.len(), 7);
        assert_eq!(
            result
                .availability_statuses
                .iter()
                .filter(|status| status.as_str() == "available")
                .count(),
            3
        );
        assert_eq!(
            result
                .availability_statuses
                .iter()
                .filter(|status| status.as_str() == "unavailable")
                .count(),
            4
        );
        assert_eq!(result.directional_contributions.len(), 7);
        for (index, definition) in profile_variables(MarketProfile::Forex).iter().enumerate() {
            assert_eq!(result.feature_names[index], definition.key);
        }
    }

    #[test]
    fn six_of_seven_variables_must_wait_even_if_a_lower_coverage_override_is_supplied() {
        let mut input = snapshot(MarketProfile::Forex);
        input.variables.truncate(6);
        let config = MarketMechanicsConfig {
            minimum_coverage: 0.70,
            ..MarketMechanicsConfig::default()
        };
        let result = evaluate_market_snapshot(&input, &config).unwrap();
        assert_eq!(result.decision, "WAIT");
        assert!((result.coverage - 6.0 / 7.0).abs() < 1e-12);
        assert_eq!(result.unavailable_features.len(), 1);
    }

    #[test]
    fn observations_not_available_at_the_decision_cutoff_are_rejected() {
        let mut input = snapshot(MarketProfile::Forex);
        input.variables[0].available_at_ms = Some(10_001);
        assert_eq!(
            evaluate_market_snapshot(&input, &MarketMechanicsConfig::default()),
            Err(MarketMechanicsError::InvalidTimestamp)
        );
    }

    #[test]
    fn observed_values_reject_nonpositive_provenance_timestamps() {
        let mut input = snapshot(MarketProfile::Forex);
        input.variables[0].event_time_ms = Some(0);
        assert_eq!(
            evaluate_market_snapshot(&input, &MarketMechanicsConfig::default()),
            Err(MarketMechanicsError::InvalidTimestamp)
        );
        input.variables[0].event_time_ms = Some(9_000);
        input.variables[0].available_at_ms = Some(-1);
        assert_eq!(
            evaluate_market_snapshot(&input, &MarketMechanicsConfig::default()),
            Err(MarketMechanicsError::InvalidTimestamp)
        );
    }

    #[test]
    fn observed_values_require_explicit_source_and_causal_timestamps() {
        let mut input = snapshot(MarketProfile::Stocks);
        input.variables[0].source = None;
        assert_eq!(
            evaluate_market_snapshot(&input, &MarketMechanicsConfig::default()),
            Err(MarketMechanicsError::InvalidTimestamp)
        );
        input.variables[0].source = Some("provider".into());
        input.variables[0].event_time_ms = None;
        assert_eq!(
            evaluate_market_snapshot(&input, &MarketMechanicsConfig::default()),
            Err(MarketMechanicsError::InvalidTimestamp)
        );
    }

    #[test]
    fn profile_mismatch_is_rejected_instead_of_relabelled() {
        let mut input = snapshot(MarketProfile::Stocks);
        input.variables[0].key = "open_interest_change".into();
        assert!(matches!(
            evaluate_market_snapshot(&input, &MarketMechanicsConfig::default()),
            Err(MarketMechanicsError::UnknownVariable(_))
        ));
    }
}
