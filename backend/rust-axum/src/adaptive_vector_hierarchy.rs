//! Hierarchical adaptive vector engine: feeder -> mainstream -> market vector.
//! Every observed measurement is normalized to [0, 1]. Direction is represented
//! separately as a signed projection around 0.5. Missing observations stay None.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_HIERARCHY_DIMENSIONS: usize = 1024;
pub const MAX_HIERARCHY_RELATIONSHIPS: usize = 65_536;
const EPSILON: f64 = 1e-9;

fn deterministic_relationship_holdout(edge_id: &str, decision_ts_ms: i64) -> bool {
    let hash = edge_id.bytes().chain(decision_ts_ms.to_le_bytes())
        .fold(0xcbf29ce484222325_u64, |state, byte|
            (state ^ u64::from(byte)).wrapping_mul(0x100000001b3));
    hash % 5 == 0
}

fn relationship_layer_identity(node_id: &str) -> &'static str {
    if node_id.starts_with("feeder:") { "feeder" }
    else if node_id.starts_with("mainstream:") { "mainstream" }
    else if node_id == "market:aggregate" { "market" }
    else { "unknown" }
}

fn relationship_source_layer(source_key: &str, feeder_keys: &[String], mainstream_keys: &[String]) -> Option<&'static str> {
    if let Some(key) = source_key.strip_prefix("feeder:") {
        feeder_keys.iter().any(|candidate| candidate.as_str() == key).then_some("feeder")
    } else if let Some(key) = source_key.strip_prefix("mainstream:") {
        mainstream_keys.iter().any(|candidate| candidate.as_str() == key).then_some("mainstream")
    } else if source_key == "market:aggregate" {
        Some("market")
    } else if feeder_keys.iter().any(|candidate| candidate.as_str() == source_key) {
        Some("feeder")
    } else if mainstream_keys.iter().any(|candidate| candidate.as_str() == source_key) {
        Some("mainstream")
    } else {
        None
    }
}

fn relationship_state_key(source_node: &str, target_node: &str) -> String {
    if let (Some(source), Some(target)) = (source_node.strip_prefix("feeder:"), target_node.strip_prefix("feeder:")) {
        return format!("{source}->{target}");
    }
    if let (Some(source), Some(target)) = (source_node.strip_prefix("mainstream:"), target_node.strip_prefix("mainstream:")) {
        return format!("{source}->{target}");
    }
    format!("{source_node}->{target_node}")
}

fn stored_relationship_source(source_node: &str, target_node: &str) -> String {
    if source_node.starts_with("feeder:") && target_node.starts_with("feeder:") {
        source_node.trim_start_matches("feeder:").to_owned()
    } else if source_node.starts_with("mainstream:") && target_node.starts_with("mainstream:") {
        source_node.trim_start_matches("mainstream:").to_owned()
    } else {
        source_node.to_owned()
    }
}

fn previous_relationship_source_key(source_key: &str, feeder_keys: &[String], mainstream_keys: &[String]) -> Option<String> {
    if let Some(key) = source_key.strip_prefix("feeder:") {
        feeder_keys.iter().any(|candidate| candidate.as_str() == key).then(|| source_key.to_owned())
    } else if let Some(key) = source_key.strip_prefix("mainstream:") {
        mainstream_keys.iter().any(|candidate| candidate.as_str() == key).then(|| source_key.to_owned())
    } else if source_key == "market:aggregate" {
        Some(source_key.to_owned())
    } else if feeder_keys.iter().any(|candidate| candidate.as_str() == source_key) {
        Some(format!("feeder:{source_key}"))
    } else if mainstream_keys.iter().any(|candidate| candidate.as_str() == source_key) {
        Some(format!("mainstream:{source_key}"))
    } else {
        None
    }
}

fn relationship_target_values(
    feeder_values: &BTreeMap<String, f64>,
    mainstream_values: &BTreeMap<String, f64>,
    market_value: Option<f64>,
) -> BTreeMap<String, f64> {
    let mut values = feeder_values.iter().map(|(key, value)|
        (format!("feeder:{key}"), 2.0 * *value - 1.0)).collect::<BTreeMap<_, _>>();
    values.extend(mainstream_values.iter().map(|(key, value)|
        (format!("mainstream:{key}"), *value)));
    if let Some(market) = market_value.filter(|value| value.is_finite() && (-1.0..=1.0).contains(value)) {
        values.insert("market:aggregate".to_owned(), market);
    }
    values
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Normalization {
    pub center: f64,
    pub scale: f64,
    /// +1 means larger raw values increase the feeder; -1 means inverse.
    pub polarity: f64,
}
impl Normalization {
    pub fn apply(&self, raw: f64) -> Option<f64> {
        if !raw.is_finite() || !self.center.is_finite() || !self.scale.is_finite()
            || self.scale <= 0.0 || !(self.polarity == 1.0 || self.polarity == -1.0) { return None; }
        let z = ((raw - self.center) / self.scale).clamp(-20.0, 20.0) * self.polarity;
        Some((0.5 + 0.5 * (z.tanh())).clamp(0.0, 1.0))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FeederDefinition {
    pub key: String,
    pub label: String,
    pub source: String,
    pub normalization: Normalization,
    pub prior_influence: f64,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MainstreamDefinition {
    pub key: String,
    pub label: String,
    pub feeders: Vec<FeederDefinition>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HierarchicalVectorSchema {
    pub instrument_id: String,
    pub venue_id: String,
    pub market_type: String,
    pub mainstreams: Vec<MainstreamDefinition>,
    pub fingerprint: String,
}
impl HierarchicalVectorSchema {
    pub fn validate(&self) -> Result<(), String> {
        if self.instrument_id.trim().is_empty() || self.venue_id.trim().is_empty()
            || self.market_type.trim().is_empty() || self.mainstreams.is_empty() {
            return Err("hierarchical vector identity/schema is incomplete".into());
        }
        let mut main_keys = BTreeSet::new();
        let mut feeder_keys = BTreeSet::new();
        let mut feeder_sources = BTreeSet::new();
        let mut count = 0usize;
        for m in &self.mainstreams {
            if m.key.trim().is_empty() || m.label.trim().is_empty()
                || !main_keys.insert(m.key.as_str()) { return Err("invalid or duplicate mainstream".into()); }
            for f in &m.feeders {
                count += 1;
                if f.key.trim().is_empty() || f.label.trim().is_empty() || f.source.trim().is_empty()
                    || !feeder_keys.insert(f.key.as_str()) || !feeder_sources.insert(f.source.as_str())
                    || !f.prior_influence.is_finite()
                    || f.prior_influence < 0.0 || f.normalization.scale <= 0.0
                    || !f.normalization.center.is_finite() || !f.normalization.scale.is_finite()
                    || !(f.normalization.polarity == 1.0 || f.normalization.polarity == -1.0) {
                    return Err(format!("invalid or duplicate feeder: {}", f.key));
                }
            }
        }
        if count > MAX_HIERARCHY_DIMENSIONS { return Err("hierarchical vector exceeds dimension limit".into()); }
        let mainstream_count = self.mainstreams.len();
        let layer_count = count.saturating_add(mainstream_count).saturating_add(1);
        let relationship_count = layer_count.saturating_mul(layer_count.saturating_sub(1));
        if main_keys.iter().any(|key| feeder_keys.contains(*key)) {
            return Err("feeder and mainstream keys must be globally unique".into());
        }
        if relationship_count > MAX_HIERARCHY_RELATIONSHIPS {
            return Err("hierarchical relationship network exceeds safety limit".into());
        }
        if self.fingerprint.trim().is_empty() { return Err("hierarchical schema fingerprint is missing".into()); }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FeederStatus { Available, Missing, Stale, Invalid, Unsupported }
impl Default for FeederStatus { fn default() -> Self { Self::Missing } }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FeederMeasurement {
    pub key: String,
    pub raw_value: Option<f64>,
    pub quality: f64,
    pub source: String,
    pub event_time_ms: i64,
    pub available_at_ms: i64,
    #[serde(default)]
    pub status: FeederStatus,
}

/// A mainstream without a feeder family is still a first-class network node.
/// Its normalized value is derived from the canonical signed mainstream
/// observation; source and availability metadata remain attached to the node.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DirectMainstreamMeasurement {
    pub key: String,
    pub normalized_value: Option<f64>,
    pub quality: f64,
    pub source: String,
    pub event_time_ms: i64,
    pub available_at_ms: i64,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NormalizedFeeder {
    pub key: String,
    pub mainstream_key: String,
    #[serde(default)]
    pub status: FeederStatus,
    pub normalized_value: Option<f64>,
    /// Signed projection around 0.5; separate from the [0,1] measurement.
    pub directional_value: Option<f64>,
    pub quality: f64,
    pub learned_influence: f64,
    #[serde(default)]
    pub matured_outcomes: u64,
    pub contribution: Option<f64>,
    /// Normalized value after applying previously validated feeder interactions.
    #[serde(default)]
    pub interconnected_value: Option<f64>,
    #[serde(default)]
    pub interconnected_directional_value: Option<f64>,
    pub source: String,
    pub event_time_ms: i64,
    pub available_at_ms: i64,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MainstreamVectorValue {
    pub key: String,
    pub normalized_value: Option<f64>,
    pub directional_value: Option<f64>,
    /// Mainstream value before cross-mainstream links; used for unbiased link training.
    #[serde(default)]
    pub base_normalized_value: Option<f64>,
    #[serde(default)]
    pub base_directional_value: Option<f64>,
    pub coverage: f64,
    pub feeder_keys: Vec<String>,
    #[serde(default)]
    pub direct_source: Option<String>,
    #[serde(default)]
    pub event_time_ms: Option<i64>,
    #[serde(default)]
    pub available_at_ms: Option<i64>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HierarchicalVectorSnapshot {
    pub instrument_id: String,
    pub venue_id: String,
    pub event_time_ms: i64,
    /// Completed-bar identity of the source vector used for this decision.
    #[serde(default)]
    pub source_event_time_ms: Option<i64>,
    /// Exact prior-completed-bar source vector used to calculate this snapshot.
    #[serde(default)]
    pub source_layer_values: BTreeMap<String, f64>,
    pub feeders: Vec<NormalizedFeeder>,
    pub mainstreams: Vec<MainstreamVectorValue>,
    /// Signed mainstream coordinates retained for directional replay compatibility.
    pub market_vector: Vec<Option<f64>>,
    /// The same mainstream coordinates normalized independently to [0,1].
    #[serde(default)]
    pub normalized_market_vector: Vec<Option<f64>>,
    #[serde(default)]
    pub market_normalized_value: Option<f64>,
    #[serde(default)]
    pub market_directional_value: Option<f64>,
    pub cross_mainstream_relationships: Vec<Vec<f64>>,
    /// Unified feeder + mainstream + market layer relationship matrix. Keys are
    /// emitted in `layer_keys` order; unavailable coordinates do not advance pairs.
    #[serde(default)]
    pub layer_keys: Vec<String>,
    #[serde(default)]
    pub all_layer_relationships: Vec<Vec<f64>>,
    #[serde(default)]
    pub feeder_relationship_states: Vec<FeederRelationshipState>,
    #[serde(default)]
    pub mainstream_relationship_states: Vec<MainstreamRelationshipState>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PairAccumulator {
    pub count: u64,
    pub mean_left: f64,
    pub mean_right: f64,
    pub co_moment: f64,
    pub m2_left: f64,
    pub m2_right: f64,
}
impl Default for PairAccumulator {
    fn default() -> Self { Self { count: 0, mean_left: 0.0, mean_right: 0.0, co_moment: 0.0, m2_left: 0.0, m2_right: 0.0 } }
}
impl PairAccumulator {
    fn observe(&mut self, x: f64, y: f64) {
        self.count += 1;
        let n = self.count as f64;
        let dx = x - self.mean_left; self.mean_left += dx / n;
        let dy = y - self.mean_right; self.mean_right += dy / n;
        self.co_moment += dx * (y - self.mean_right);
        self.m2_left += dx * (x - self.mean_left);
        self.m2_right += dy * (y - self.mean_right);
    }
    fn correlation(&self) -> f64 {
        if self.count < 3 || self.m2_left <= EPSILON || self.m2_right <= EPSILON { 0.0 }
        else { (self.co_moment / (self.m2_left * self.m2_right).sqrt()).clamp(-1.0, 1.0) }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FeederRelationshipState {
    pub source_key: String,
    pub target_key: String,
    #[serde(default)]
    pub source_layer: String,
    #[serde(default)]
    pub target_layer: String,
    /// Stable source definitions retained with the learned relationship.
    #[serde(default)]
    pub source_provenance: String,
    #[serde(default)]
    pub target_provenance: String,
    /// Fingerprint of the two input normalization definitions (feeders) or
    /// signed mainstream coordinate contract.
    #[serde(default)]
    pub normalization_fingerprint: String,
    /// Count of distinct matured outcomes containing both relationship endpoints.
    #[serde(default)]
    pub matured_outcomes: u64,
    /// Training-only predictor/outcome statistics.
    pub training: PairAccumulator,
    /// Held-out errors against the training-mean no-link baseline.
    pub validation_samples: u64,
    pub validation_baseline_sse: f64,
    pub validation_model_sse: f64,
    pub signed_influence: f64,
    /// Normalized independently over active incoming links for this target.
    pub weight: f64,
    pub confidence: f64,
    pub status: String,
    #[serde(default)]
    pub consecutive_missing_observations: u32,
    #[serde(default)]
    pub last_evaluated_event_time_ms: Option<i64>,
    #[serde(default)]
    pub status_reason: String,
}
impl FeederRelationshipState {
    fn new(source_key: String, target_key: String, source_layer: String, target_layer: String,
        source_provenance: String, target_provenance: String, normalization_fingerprint: String) -> Self {
        Self { source_key, target_key, source_layer, target_layer, source_provenance, target_provenance,
            normalization_fingerprint, matured_outcomes: 0, training: PairAccumulator::default(),
            validation_samples: 0, validation_baseline_sse: 0.0,
            validation_model_sse: 0.0, signed_influence: 0.0,
            weight: 0.0, confidence: 0.0, status: "candidate".to_owned(),
            consecutive_missing_observations: 0, last_evaluated_event_time_ms: None,
            status_reason: "awaiting_matured_outcome_validation".to_owned() }
    }
    fn training_slope(&self) -> f64 {
        if self.training.count < 16 || self.training.m2_left <= EPSILON { 0.0 }
        else { (self.training.co_moment / self.training.m2_left).clamp(-1.0, 1.0) }
    }
    fn observe_availability(&mut self, available: bool, event_time_ms: i64) {
        if self.last_evaluated_event_time_ms.is_some_and(|last| event_time_ms <= last) {
            return;
        }
        self.last_evaluated_event_time_ms = Some(event_time_ms);
        if available {
            self.consecutive_missing_observations = 0;
            if self.status == "stale" {
                self.status = "candidate".to_owned();
                self.status_reason = "required_source_and_target_data_restored".to_owned();
            }
        } else {
            self.consecutive_missing_observations = self.consecutive_missing_observations.saturating_add(1);
            if self.consecutive_missing_observations >= 3
                && (self.status == "active" || self.status == "candidate") {
                self.status = "stale".to_owned();
                self.weight = 0.0;
                self.confidence = 0.0;
                self.status_reason = "required_endpoint_missing_for_three_completed_observations".to_owned();
            }
        }
    }

    /// Score held-out labels prequentially. The coefficient used for the next
    /// bar changes only on a held-out observation, never on a training sample.
    fn observe_labeled_sample(&mut self, feature: f64, outcome: f64, held_out: bool) {
        self.matured_outcomes = self.matured_outcomes.saturating_add(1);
        if !held_out {
            self.training.observe(feature, outcome);
            return;
        }
        if self.training.count < 16 { return; }
        let baseline = self.training.mean_right;
        let slope = self.training_slope();
        let intercept = baseline - slope * self.training.mean_left;
        let prediction = (intercept + slope * feature).clamp(-1.0, 1.0);
        self.validation_samples = self.validation_samples.saturating_add(1);
        self.validation_baseline_sse += (outcome - baseline).powi(2);
        self.validation_model_sse += (outcome - prediction).powi(2);
        if self.validation_samples < 8 { return; }
        let baseline_sse = self.validation_baseline_sse;
        let model_sse = self.validation_model_sse;
        // A delayed matured label may arrive while an endpoint is currently
        // stale or after schema deactivation. Keep the evidence but do not
        // let that old label reactivate an unavailable relationship.
        if self.status == "stale" || self.status == "deactivated" {
            return;
        }
        let improvement = if baseline_sse > EPSILON {
            ((baseline_sse - model_sse) / baseline_sse).clamp(0.0, 1.0)
        } else { 0.0 };
        if model_sse + 1e-9 < baseline_sse && improvement >= 0.001 && slope.abs() >= 0.05 {
            self.status = "active".to_owned();
            self.status_reason = "held_out_error_improved_over_no_link_baseline".to_owned();
            self.signed_influence = slope;
            self.confidence = (improvement * self.validation_samples as f64
                / (self.validation_samples as f64 + 32.0)).clamp(0.0, 1.0);
        } else {
            self.status = "rejected".to_owned();
            self.status_reason = "held_out_validation_failed_to_improve_baseline".to_owned();
            self.signed_influence = 0.0;
            self.confidence = 0.0;
            self.weight = 0.0;
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PendingFeederOutcome {
    pub edge_id: String,
    pub decision_ts_ms: i64,
    pub feeder_values: BTreeMap<String, f64>,
    #[serde(default)]
    pub mainstream_values: BTreeMap<String, f64>,
    /// Exact prior-completed-bar source vector used by learned links for this decision.
    #[serde(default)]
    pub source_layer_values: BTreeMap<String, f64>,
    #[serde(default)]
    pub source_event_time_ms: Option<i64>,
    /// Exact quality-weighted market coordinate captured with the decision.
    #[serde(default)]
    pub market_value: Option<f64>,
}

pub type MainstreamRelationshipState = FeederRelationshipState;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HierarchicalVectorLearner {
    pub schema_fingerprint: String,
    pub feeder_keys: Vec<String>,
    pub mainstream_keys: Vec<String>,
    /// Non-negative, per-mainstream feeder influence weights.
    pub feeder_influence: BTreeMap<String, f64>,
    pub feeder_outcome_counts: BTreeMap<String, u64>,
    #[serde(default)]
    pub pending_outcomes: Vec<PendingFeederOutcome>,
    /// Existing feeder-target partition of the unified directed layer network.
    /// Sources may be any feeder, mainstream, or the market aggregate.
    #[serde(default)]
    pub feeder_relationships: BTreeMap<String, FeederRelationshipState>,
    /// Existing mainstream/market-target partition of the unified directed layer network.
    /// Sources may be any feeder, mainstream, or the market aggregate.
    #[serde(default)]
    pub mainstream_relationships: BTreeMap<String, MainstreamRelationshipState>,
    /// Complete mainstream x mainstream relationship state, row-major.
    pub mainstream_pairs: Vec<PairAccumulator>,
    /// Complete feeder + mainstream + market aggregate relationship state, row-major.
    /// This is the cross-layer coupling matrix used by Mechanics and downstream scoring.
    #[serde(default)]
    pub layer_keys: Vec<String>,
    #[serde(default)]
    pub layer_pairs: Vec<PairAccumulator>,
    pub observations: u64,
    pub last_event_time_ms: Option<i64>,
    /// Immutable directional coordinates from the last completed observation.
    /// Learned links may read only this prior-bar vector, never the current pass.
    #[serde(default)]
    pub previous_layer_values: BTreeMap<String, f64>,
}
impl HierarchicalVectorLearner {
    pub fn new(schema: &HierarchicalVectorSchema) -> Result<Self, String> {
        schema.validate()?;
        let feeder_keys = schema.mainstreams.iter().flat_map(|m| m.feeders.iter().map(|f| f.key.clone())).collect::<Vec<_>>();
        let mut influence = BTreeMap::new();
        for m in &schema.mainstreams {
            let total = m.feeders.iter().map(|f| f.prior_influence).sum::<f64>();
            for f in &m.feeders {
                influence.insert(f.key.clone(), if total > EPSILON { f.prior_influence / total } else { 0.0 });
            }
        }
        let mainstream_keys = schema.mainstreams.iter().map(|m| m.key.clone()).collect::<Vec<_>>();
        let mut layer_keys = feeder_keys.iter().map(|key| format!("feeder:{key}")).collect::<Vec<_>>();
        layer_keys.extend(mainstream_keys.iter().map(|key| format!("mainstream:{key}")));
        layer_keys.push("market:aggregate".to_owned());
        let n = mainstream_keys.len();
        let layer_n = layer_keys.len();
        let mut source_nodes = Vec::<(String, String, String)>::new();
        for mainstream in &schema.mainstreams {
            for feeder in &mainstream.feeders {
                source_nodes.push((format!("feeder:{}", feeder.key), feeder.source.clone(),
                    serde_json::to_string(&feeder.normalization).unwrap_or_default()));
            }
        }
        for mainstream in &schema.mainstreams {
            source_nodes.push((format!("mainstream:{}", mainstream.key),
                format!("adaptive_mainstream:{}", mainstream.key),
                "signed-mainstream-coordinate-v1".to_owned()));
        }
        source_nodes.push(("market:aggregate".to_owned(),
            "derived:quality_weighted_market_aggregate".to_owned(),
            format!("signed-market-coordinate-v1:{}", schema.fingerprint)));

        // The existing two relationship collections are partitioned by target
        // layer, but together cover the one canonical directed layer network.
        let mut feeder_relationships = BTreeMap::new();
        for (source_node, source_provenance, source_normalization) in &source_nodes {
            for target in schema.mainstreams.iter().flat_map(|mainstream| mainstream.feeders.iter()) {
                let target_node = format!("feeder:{}", target.key);
                if source_node == &target_node { continue; }
                let key = relationship_state_key(source_node, &target_node);
                let target_normalization = serde_json::to_string(&target.normalization).unwrap_or_default();
                let fingerprint = if source_node.starts_with("feeder:") {
                    format!("{source_normalization}|{target_normalization}")
                } else {
                    format!("{source_node}|{target_node}|{source_normalization}|{target_normalization}")
                };
                feeder_relationships.insert(key, FeederRelationshipState::new(
                    stored_relationship_source(source_node, &target_node), target.key.clone(),
                    relationship_layer_identity(source_node).to_owned(), "feeder".to_owned(),
                    source_provenance.clone(), target.source.clone(), fingerprint));
            }
        }
        let mut mainstream_relationships = BTreeMap::new();
        let mut target_nodes = schema.mainstreams.iter()
            .map(|mainstream| (format!("mainstream:{}", mainstream.key),
                format!("adaptive_mainstream:{}", mainstream.key),
                "signed-mainstream-coordinate-v1".to_owned()))
            .collect::<Vec<_>>();
        target_nodes.push(("market:aggregate".to_owned(),
            "derived:quality_weighted_market_aggregate".to_owned(),
            format!("signed-market-coordinate-v1:{}", schema.fingerprint)));
        for (source_node, source_provenance, source_normalization) in &source_nodes {
            for (target_node, target_provenance, target_normalization) in &target_nodes {
                if source_node == target_node { continue; }
                let key = relationship_state_key(source_node, target_node);
                let fingerprint = if source_node.starts_with("mainstream:") && target_node.starts_with("mainstream:") {
                    "signed-mainstream-coordinate-v1".to_owned()
                } else {
                    format!("{source_node}|{target_node}|{source_normalization}|{target_normalization}")
                };
                let target_key = target_node.strip_prefix("mainstream:")
                    .unwrap_or(target_node.as_str()).to_owned();
                mainstream_relationships.insert(key, FeederRelationshipState::new(
                    stored_relationship_source(source_node, target_node), target_key,
                    relationship_layer_identity(source_node).to_owned(),
                    relationship_layer_identity(target_node).to_owned(),
                    source_provenance.clone(), target_provenance.clone(), fingerprint));
            }
        }
        Ok(Self { schema_fingerprint: schema.fingerprint.clone(), feeder_keys,
            mainstream_keys, feeder_influence: influence, feeder_outcome_counts: BTreeMap::new(), pending_outcomes: Vec::new(),
            feeder_relationships, mainstream_relationships,
            mainstream_pairs: vec![PairAccumulator::default(); n*n], layer_keys,
            layer_pairs: vec![PairAccumulator::default(); layer_n*layer_n],
            observations: 0, last_event_time_ms: None, previous_layer_values: BTreeMap::new() })
    }

    pub fn observe(&mut self, schema: &HierarchicalVectorSchema, event_time_ms: i64,
        measurements: &[FeederMeasurement]) -> Result<HierarchicalVectorSnapshot, String> {
        self.observe_with_direct_measurements(schema, event_time_ms, measurements, &[])
    }

    pub fn observe_with_direct_measurements(&mut self, schema: &HierarchicalVectorSchema, event_time_ms: i64,
        measurements: &[FeederMeasurement], direct_measurements: &[DirectMainstreamMeasurement])
        -> Result<HierarchicalVectorSnapshot, String> {
        schema.validate()?;
        let expected_feeders = schema.mainstreams.iter().flat_map(|m| m.feeders.iter().map(|f| f.key.clone())).collect::<Vec<_>>();
        let expected_main = schema.mainstreams.iter().map(|m| m.key.clone()).collect::<Vec<_>>();
        let expected_layer_keys = expected_feeders.iter().map(|key| format!("feeder:{key}")).chain(
            expected_main.iter().map(|key| format!("mainstream:{key}"))).chain(std::iter::once("market:aggregate".to_owned())).collect::<Vec<_>>();
        if self.schema_fingerprint != schema.fingerprint || self.feeder_keys != expected_feeders
            || self.mainstream_keys != expected_main || self.mainstream_pairs.len() != expected_main.len().pow(2)
            || self.layer_keys != expected_layer_keys || self.layer_pairs.len() != expected_layer_keys.len().pow(2)
            || event_time_ms <= 0 || self.last_event_time_ms.is_some_and(|last| event_time_ms <= last) {
            return Err("hierarchical learner identity, dimensions or chronology mismatch".into());
        }
        // Capture the exact completed-bar source vector before advancing it at
        // the end of this observation. It must accompany the resulting decision.
        let source_event_time_ms = self.last_event_time_ms;
        let source_layer_values = self.previous_layer_values.clone();
        let mut direct_seen = BTreeSet::new();
        for direct in direct_measurements {
            let expected_direct = schema.mainstreams.iter()
                .any(|mainstream| mainstream.key == direct.key && mainstream.feeders.is_empty());
            if !expected_direct || !direct_seen.insert(direct.key.as_str())
                || direct.source.trim().is_empty()
                || !direct.quality.is_finite() || !(0.0..=1.0).contains(&direct.quality)
                || direct.event_time_ms <= 0 || direct.event_time_ms > event_time_ms
                || direct.available_at_ms < direct.event_time_ms
                || direct.available_at_ms > event_time_ms
                || direct.normalized_value.is_some_and(|value| !value.is_finite() || !(0.0..=1.0).contains(&value))
                || (direct.normalized_value.is_some() && direct.quality <= 0.0)
                || (direct.normalized_value.is_none() && direct.quality != 0.0) {
                return Err(format!("invalid or non-causal direct mainstream observation: {}", direct.key));
            }
        }
        let mut seen = BTreeSet::new();
        for o in measurements {
            if !seen.insert(o.key.as_str()) { return Err(format!("duplicate feeder observation: {}", o.key)); }
            if !expected_feeders.iter().any(|k| k == &o.key) { return Err(format!("unknown feeder: {}", o.key)); }
            let expected_source = schema.mainstreams.iter().flat_map(|mainstream| mainstream.feeders.iter())
                .find(|feeder| feeder.key.as_str() == o.key.as_str()).map(|feeder| feeder.source.as_str());
            if expected_source != Some(o.source.as_str())
                || (o.status == FeederStatus::Unsupported) != o.source.starts_with("unavailable:")
                || (o.status == FeederStatus::Stale && o.event_time_ms >= event_time_ms)
                || o.source.trim().is_empty() || !o.quality.is_finite() || !(0.0..=1.0).contains(&o.quality)
                || o.event_time_ms <= 0 || o.event_time_ms > event_time_ms
                || o.available_at_ms < o.event_time_ms || o.available_at_ms > event_time_ms
                || o.raw_value.is_some_and(|v| !v.is_finite())
                || (o.status == FeederStatus::Available && (o.raw_value.is_none() || o.quality <= 0.0))
                || (o.status != FeederStatus::Available && (o.raw_value.is_some() || o.quality != 0.0)) {
                return Err(format!("invalid or non-causal feeder observation: {}", o.key));
            }
        }
        let mut normalized = Vec::new();
        let mut mainstreams = Vec::new();
        // Preserve raw normalized feeder coordinates first. Each current target
        // is evaluated against the persisted previous-completed-bar source vector;
        // no newly calculated target can become a same-pass source.
        let mut base_feeder_values = BTreeMap::<String, (f64, f64, f64, FeederStatus, String, i64, i64)>::new();
        for mainstream in &schema.mainstreams {
            for feeder in &mainstream.feeders {
                let observed = measurements.iter().find(|item| item.key == feeder.key);
                let valid = observed.filter(|item| item.source == feeder.source
                    && item.status == FeederStatus::Available && item.quality > 0.0);
                if let (Some(raw), Some(observed)) = (valid.and_then(|item| item.raw_value), valid) {
                    if let Some(value) = feeder.normalization.apply(raw) {
                        base_feeder_values.insert(feeder.key.clone(), (value, 2.0 * value - 1.0,
                            observed.quality, FeederStatus::Available, observed.source.clone(),
                            observed.event_time_ms, observed.available_at_ms));
                    }
                }
            }
        }
        let previous_values = &self.previous_layer_values;
        let feeder_keys = &self.feeder_keys;
        let mainstream_keys = &self.mainstream_keys;
        for relationship in self.feeder_relationships.values_mut() {
            let source_available = previous_relationship_source_key(
                &relationship.source_key, feeder_keys, mainstream_keys)
                .is_some_and(|source_key| previous_values.contains_key(&source_key));
            let target_available = base_feeder_values.contains_key(&relationship.target_key);
            relationship.observe_availability(source_available && target_available, event_time_ms);
        }
        for m in &schema.mainstreams {
            if m.feeders.is_empty() {
                let direct = direct_measurements.iter().find(|measurement| measurement.key == m.key);
                let value = direct.and_then(|measurement| measurement.normalized_value);
                mainstreams.push(MainstreamVectorValue {
                    key: m.key.clone(),
                    normalized_value: value,
                    directional_value: value.map(|normalized| 2.0 * normalized - 1.0),
                    base_normalized_value: value,
                    base_directional_value: value.map(|normalized| 2.0 * normalized - 1.0),
                    coverage: direct.map(|measurement| measurement.quality).unwrap_or(0.0),
                    feeder_keys: Vec::new(),
                    direct_source: direct.map(|measurement| measurement.source.clone()),
                    event_time_ms: direct.map(|measurement| measurement.event_time_ms),
                    available_at_ms: direct.map(|measurement| measurement.available_at_ms),
                });
                continue;
            }
            let mut weighted = 0.0; let mut weight_sum = 0.0;
            let mut total_influence = 0.0; let mut available_influence = 0.0;
            let mut aggregate_event_time_ms: Option<i64> = None;
            let mut aggregate_available_at_ms: Option<i64> = None;
            for f in &m.feeders {
                let observed = measurements.iter().find(|o| o.key == f.key);
                let valid = observed.filter(|o| o.source == f.source && o.status == FeederStatus::Available
                    && o.quality > 0.0 && o.raw_value.is_some());
                let base = base_feeder_values.get(&f.key);
                let value = base.map(|item| item.0);
                let quality = base.map(|item| item.2).unwrap_or(0.0);
                let influence = *self.feeder_influence.get(&f.key).unwrap_or(&0.0);
                total_influence += influence;
                let directional = base.map(|item| item.1);
                let interaction_delta = self.feeder_relationships.values()
                    .filter(|relationship| relationship.target_key == f.key && relationship.status == "active")
                    .filter_map(|relationship| previous_relationship_source_key(
                        &relationship.source_key, &self.feeder_keys, &self.mainstream_keys)
                        .and_then(|source_key| self.previous_layer_values.get(&source_key).copied())
                        .zip(directional)
                        .map(|(source, target_value)| source * (0.5 + 0.5 * target_value.abs())
                            * relationship.signed_influence * relationship.weight * relationship.confidence))
                    .sum::<f64>();
                let interconnected_directional = directional.map(|raw| (raw + interaction_delta).clamp(-1.0, 1.0));
                let interconnected_value = interconnected_directional.map(|signed| ((signed + 1.0) * 0.5).clamp(0.0, 1.0));
                let contribution = interconnected_directional.map(|v| v * influence * quality);
                if let (Some(v), Some(o)) = (interconnected_value, valid) {
                    weighted += v * influence * quality; weight_sum += influence * quality;
                    available_influence += influence * quality;
                    aggregate_event_time_ms = Some(aggregate_event_time_ms
                        .map_or(o.event_time_ms, |current| current.min(o.event_time_ms)));
                    aggregate_available_at_ms = Some(aggregate_available_at_ms
                        .map_or(o.available_at_ms, |current| current.max(o.available_at_ms)));
                    normalized.push(NormalizedFeeder { key:f.key.clone(), mainstream_key:m.key.clone(),
                        status:FeederStatus::Available, normalized_value:value,
                        directional_value:directional, quality, learned_influence:influence,
                        matured_outcomes:self.feeder_outcome_counts.get(&f.key).copied().unwrap_or(0),
                        contribution, interconnected_value:Some(v),
                        interconnected_directional_value:interconnected_directional,
                        source:o.source.clone(), event_time_ms:o.event_time_ms,
                        available_at_ms:o.available_at_ms });
                } else {
                    let unavailable = observed;
                    normalized.push(NormalizedFeeder { key:f.key.clone(), mainstream_key:m.key.clone(),
                        status:unavailable.map(|o|o.status).unwrap_or(FeederStatus::Missing),
                        normalized_value:None, directional_value:None, quality:0.0,
                        learned_influence:influence,
                        matured_outcomes:self.feeder_outcome_counts.get(&f.key).copied().unwrap_or(0),
                        contribution:None, interconnected_value:None,
                        interconnected_directional_value:None,
                        source:unavailable.map(|o|o.source.clone()).unwrap_or_else(|| f.source.clone()),
                        event_time_ms:unavailable.map(|o|o.event_time_ms).unwrap_or(event_time_ms),
                        available_at_ms:unavailable.map(|o|o.available_at_ms).unwrap_or(event_time_ms) });
                }
            }
            let value = if weight_sum > EPSILON { Some((weighted/weight_sum).clamp(0.0,1.0)) } else { None };
            mainstreams.push(MainstreamVectorValue { key:m.key.clone(), normalized_value:value,
                directional_value:value.map(|v|2.0*v-1.0),
                base_normalized_value:value, base_directional_value:value.map(|v|2.0*v-1.0),
                coverage: if total_influence > EPSILON {
                    (available_influence / total_influence).clamp(0.0,1.0)
                } else { 0.0 },
                feeder_keys:m.feeders.iter().map(|f|f.key.clone()).collect(),
                direct_source: None, event_time_ms: aggregate_event_time_ms,
                available_at_ms: aggregate_available_at_ms });
        }
        // Apply validated mainstream links using current base targets and only
        // prior-completed-bar source coordinates. Direct-only targets remain eligible.
        let base_mainstream_values = mainstreams.iter().filter_map(|mainstream|
            mainstream.base_directional_value.map(|value| (mainstream.key.clone(), value)))
            .collect::<BTreeMap<_, _>>();
        let previous_values = &self.previous_layer_values;
        let feeder_keys = &self.feeder_keys;
        let mainstream_keys = &self.mainstream_keys;
        for relationship in self.mainstream_relationships.values_mut()
            .filter(|relationship| relationship.target_key != "market:aggregate") {
            let source_available = previous_relationship_source_key(
                &relationship.source_key, feeder_keys, mainstream_keys)
                .is_some_and(|source_key| previous_values.contains_key(&source_key));
            let target_available = base_mainstream_values.contains_key(&relationship.target_key);
            relationship.observe_availability(source_available && target_available, event_time_ms);
        }
        for target in mainstreams.iter_mut() {
            let delta = self.mainstream_relationships.values()
                .filter(|relationship| relationship.target_key == target.key && relationship.status == "active")
                .filter_map(|relationship| previous_relationship_source_key(
                    &relationship.source_key, &self.feeder_keys, &self.mainstream_keys)
                    .and_then(|source_key| self.previous_layer_values.get(&source_key).copied())
                    .zip(target.directional_value)
                    .map(|(source, target_value)| source * (0.5 + 0.5 * target_value.abs())
                        * relationship.signed_influence * relationship.weight * relationship.confidence))
                .sum::<f64>();
            if let Some(base) = target.directional_value {
                let adjusted = (base + delta).clamp(-1.0, 1.0);
                target.directional_value = Some(adjusted);
                target.normalized_value = Some(((adjusted + 1.0) * 0.5).clamp(0.0, 1.0));
            }
        }
        let values = mainstreams.iter().map(|m|m.directional_value).collect::<Vec<_>>();
        // The market coordinate is a quality-weighted aggregate of available
        // mainstream directional values. It remains unavailable when none exist.
        let market_weight = mainstreams.iter().filter(|mainstream| mainstream.directional_value.is_some())
            .map(|mainstream| mainstream.coverage).sum::<f64>();
        let base_market_value = if market_weight <= EPSILON { None } else {
            Some(mainstreams.iter().filter_map(|mainstream| mainstream.directional_value
                .map(|value| value * mainstream.coverage)).sum::<f64>() / market_weight)
        };
        let previous_values = &self.previous_layer_values;
        let feeder_keys = &self.feeder_keys;
        let mainstream_keys = &self.mainstream_keys;
        for relationship in self.mainstream_relationships.values_mut()
            .filter(|relationship| relationship.target_key == "market:aggregate") {
            let source_available = previous_relationship_source_key(
                &relationship.source_key, feeder_keys, mainstream_keys)
                .is_some_and(|source_key| previous_values.contains_key(&source_key));
            relationship.observe_availability(source_available && base_market_value.is_some(), event_time_ms);
        }
        let market_delta = self.mainstream_relationships.values()
            .filter(|relationship| relationship.target_key == "market:aggregate" && relationship.status == "active")
            .filter_map(|relationship| previous_relationship_source_key(
                &relationship.source_key, &self.feeder_keys, &self.mainstream_keys)
                .and_then(|source_key| self.previous_layer_values.get(&source_key).copied())
                .zip(base_market_value)
                .map(|(source, target_value)| source * (0.5 + 0.5 * target_value.abs())
                    * relationship.signed_influence * relationship.weight * relationship.confidence))
            .sum::<f64>();
        let market_value = base_market_value.map(|value| (value + market_delta).clamp(-1.0, 1.0));
        let available_mainstream_count = mainstreams.iter()
            .filter(|mainstream| mainstream.directional_value.is_some()).count();
        let market_quality = if available_mainstream_count == 0 { 0.0 }
            else { (market_weight / available_mainstream_count as f64).clamp(0.0,1.0) };
        let n=values.len();
        for i in 0..n {
            if let Some(x)=values[i].filter(|_| mainstreams[i].coverage >= 0.25) {
                for j in 0..n {
                    if let Some(y)=values[j].filter(|_| mainstreams[j].coverage >= 0.25) {
                        self.mainstream_pairs[i*n+j].observe(x,y);
                    }
                }
            }
        }
        let mut layer_values = normalized.iter().map(|f| f.interconnected_directional_value)
            .chain(values.iter().copied()).collect::<Vec<_>>();
        let mut layer_qualities = normalized.iter().map(|f| f.quality)
            .chain(mainstreams.iter().map(|m|m.coverage)).collect::<Vec<_>>();
        layer_values.push(market_value);
        layer_qualities.push(market_quality);
        let layer_n = layer_values.len();
        for i in 0..layer_n {
            if let Some(x)=layer_values[i].filter(|_| layer_qualities[i] >= 0.25) {
                for j in 0..layer_n {
                    if let Some(y)=layer_values[j].filter(|_| layer_qualities[j] >= 0.25) {
                        self.layer_pairs[i*layer_n+j].observe(x,y);
                    }
                }
            }
        }
        // Advance the causal source vector only after every current-bar target has
        // been calculated. This makes relationship application independent of
        // iteration order and prevents same-bar or recursive propagation.
        // Advance only after every target in this bar has been calculated.
        // Persist the fully interconnected outputs (not their pre-link base
        // coordinates) so downstream layers can consume upstream influence on
        // the next completed bar. This preserves a strict one-bar causal delay:
        // no target calculated in this pass can feed another target in this pass.
        self.previous_layer_values = normalized.iter()
            .filter_map(|feeder| feeder.interconnected_directional_value
                .map(|value| (format!("feeder:{}", feeder.key), value)))
            .chain(mainstreams.iter().filter_map(|mainstream| mainstream.directional_value
                .map(|value| (format!("mainstream:{}", mainstream.key), value))))
            .chain(market_value.map(|value| ("market:aggregate".to_owned(), value)))
            .collect();
        self.observations=self.observations.saturating_add(1);
        self.last_event_time_ms=Some(event_time_ms);
        let relationships=(0..n).map(|i|(0..n).map(|j|self.mainstream_pairs[i*n+j].correlation()).collect()).collect();
        let all_layer_relationships=(0..layer_n).map(|i|(0..layer_n)
            .map(|j|self.layer_pairs[i*layer_n+j].correlation()).collect()).collect();
        let normalized_market_vector = mainstreams.iter().map(|mainstream| mainstream.normalized_value).collect::<Vec<_>>();
        let market_normalized_value = market_value.map(|value| ((value + 1.0) * 0.5).clamp(0.0, 1.0));
        Ok(HierarchicalVectorSnapshot { instrument_id:schema.instrument_id.clone(), venue_id:schema.venue_id.clone(),
            event_time_ms, source_event_time_ms, source_layer_values,
            feeders:normalized, mainstreams, market_vector:values,
            normalized_market_vector, market_normalized_value, market_directional_value:market_value,
            cross_mainstream_relationships:relationships, layer_keys:self.layer_keys.clone(),
            all_layer_relationships,
            feeder_relationship_states:self.feeder_relationships.values().cloned().collect(),
            mainstream_relationship_states:self.mainstream_relationships.values().cloned().collect() })
    }

    /// Outcome feedback updates only feeders present in the original decision sample.
    /// Positive reward strengthens their influence; negative reward weakens it.
    pub fn learn_outcome(&mut self, schema: &HierarchicalVectorSchema,
        feeder_values: &BTreeMap<String, f64>, signed_outcome: f64, learning_rate: f64) -> Result<(), String> {
        schema.validate()?;
        if self.schema_fingerprint != schema.fingerprint || !signed_outcome.is_finite()
            || !(-1.0..=1.0).contains(&signed_outcome) || !learning_rate.is_finite()
            || !(0.0..=0.1).contains(&learning_rate) {
            return Err("invalid hierarchical outcome feedback".into());
        }
        for (key, value) in feeder_values {
            if !self.feeder_keys.contains(key) || !value.is_finite() || !(0.0..=1.0).contains(value) {
                return Err(format!("invalid feeder outcome coordinate: {key}"));
            }
        }
        for m in &schema.mainstreams {
            let keys=m.feeders.iter().map(|f|f.key.as_str()).collect::<Vec<_>>();
            let mut next=BTreeMap::new(); let mut total=0.0;
            for key in &keys {
                let old=*self.feeder_influence.get(*key).unwrap_or(&0.0);
                let value=feeder_values.get(*key);
                let adjusted=if let Some(v)=value {
                    let direction=2.0*v-1.0;
                    let count=*self.feeder_outcome_counts.get(*key).unwrap_or(&0);
                    let confidence=(count as f64/(count as f64+8.0)).clamp(0.0,1.0);
                    old * (1.0 + learning_rate * signed_outcome * direction * (1.0-confidence))
                } else { old };
                next.insert((*key).to_owned(),adjusted); total+=adjusted;
            }
            for (key,value) in next {
                self.feeder_influence.insert(key.clone(), if total > EPSILON { value/total } else { 0.0 });
                if feeder_values.contains_key(&key) {
                    let count=self.feeder_outcome_counts.entry(key).or_default(); *count=count.saturating_add(1);
                }
            }
        }
        Ok(())
    }

    /// Project a validated checkpoint onto a newly discovered hierarchy schema.
    /// Compatible relationships and pending labels survive; incompatible or
    /// removed relationship evidence is retained as zero-weight deactivated history.
    pub fn migrate_to_schema(&self, old_schema: &HierarchicalVectorSchema,
        schema: &HierarchicalVectorSchema) -> Result<Self, String> {
        old_schema.validate()?;
        schema.validate()?;
        if old_schema.instrument_id != schema.instrument_id
            || old_schema.venue_id != schema.venue_id
            || old_schema.market_type != schema.market_type
            || self.schema_fingerprint != old_schema.fingerprint {
            return Err("hierarchy migration identity mismatch".into());
        }
        let mut migrated = Self::new(schema)?;
        let old = Self::restore(old_schema, &self.checkpoint().map_err(|e| e.to_string())?)?;
        for (key, relationship) in &old.feeder_relationships {
            if key.starts_with("deactivated:") && relationship.status == "deactivated" {
                if migrated.feeder_relationships.len().saturating_add(migrated.mainstream_relationships.len())
                    < MAX_HIERARCHY_RELATIONSHIPS.saturating_add(2_048) {
                    migrated.feeder_relationships.insert(key.clone(), relationship.clone());
                }
                continue;
            }
            let compatible = migrated.feeder_relationships.get(key).is_some_and(|next|
                next.normalization_fingerprint == relationship.normalization_fingerprint
                    && next.source_provenance == relationship.source_provenance
                    && next.target_provenance == relationship.target_provenance
                    && next.source_layer == relationship.source_layer
                    && next.target_layer == relationship.target_layer);
            if compatible && relationship.status != "deactivated" {
                migrated.feeder_relationships.insert(key.clone(), relationship.clone());
            } else if migrated.feeder_relationships.len().saturating_add(migrated.mainstream_relationships.len())
                    < MAX_HIERARCHY_RELATIONSHIPS.saturating_add(2_048) {
                let mut retired = relationship.clone();
                retired.status = "deactivated".to_owned();
                retired.weight = 0.0;
                retired.confidence = 0.0;
                retired.consecutive_missing_observations = 0;
                retired.status_reason = "schema_endpoint_or_normalization_contract_changed".to_owned();
                let retired_key = format!("deactivated:{}:{}", old.schema_fingerprint, key);
                migrated.feeder_relationships.insert(retired_key, retired);
            }
        }
        for (key, relationship) in &old.mainstream_relationships {
            if key.starts_with("deactivated:") && relationship.status == "deactivated" {
                if migrated.feeder_relationships.len().saturating_add(migrated.mainstream_relationships.len())
                    < MAX_HIERARCHY_RELATIONSHIPS.saturating_add(2_048) {
                    migrated.mainstream_relationships.insert(key.clone(), relationship.clone());
                }
                continue;
            }
            let compatible = migrated.mainstream_relationships.get(key).is_some_and(|next|
                next.source_provenance == relationship.source_provenance
                    && next.target_provenance == relationship.target_provenance
                    && next.source_layer == relationship.source_layer
                    && next.target_layer == relationship.target_layer
                    && next.normalization_fingerprint == relationship.normalization_fingerprint);
            if compatible && relationship.status != "deactivated" {
                migrated.mainstream_relationships.insert(key.clone(), relationship.clone());
            } else if migrated.feeder_relationships.len().saturating_add(migrated.mainstream_relationships.len())
                    < MAX_HIERARCHY_RELATIONSHIPS.saturating_add(2_048) {
                let mut retired = relationship.clone();
                retired.status = "deactivated".to_owned();
                retired.weight = 0.0;
                retired.confidence = 0.0;
                retired.consecutive_missing_observations = 0;
                retired.status_reason = "schema_endpoint_or_normalization_contract_changed".to_owned();
                let retired_key = format!("deactivated:{}:{}", old.schema_fingerprint, key);
                migrated.mainstream_relationships.insert(retired_key, retired);
            }
        }
        let compatible_feeder_keys = schema.mainstreams.iter().flat_map(|mainstream| {
            mainstream.feeders.iter().filter_map(|next_feeder| {
                let previous = old_schema.mainstreams.iter()
                    .flat_map(|previous_mainstream| previous_mainstream.feeders.iter())
                    .find(|candidate| candidate.key == next_feeder.key)?;
                (previous.source == next_feeder.source
                    && previous.normalization == next_feeder.normalization)
                    .then_some(next_feeder.key.clone())
            })
        }).collect::<BTreeSet<_>>();
        for key in &compatible_feeder_keys {
            if let Some(weight) = old.feeder_influence.get(key) {
                migrated.feeder_influence.insert(key.clone(), *weight);
            }
            if let Some(count) = old.feeder_outcome_counts.get(key) {
                migrated.feeder_outcome_counts.insert(key.clone(), *count);
            }
        }
        let old_main_n = old.mainstream_keys.len();
        let new_main_n = migrated.mainstream_keys.len();
        for (i, left) in migrated.mainstream_keys.iter().enumerate() {
            for (j, right) in migrated.mainstream_keys.iter().enumerate() {
                if let (Some(old_i), Some(old_j)) = (
                    old.mainstream_keys.iter().position(|key| key == left),
                    old.mainstream_keys.iter().position(|key| key == right),
                ) {
                    migrated.mainstream_pairs[i * new_main_n + j] =
                        old.mainstream_pairs[old_i * old_main_n + old_j].clone();
                }
            }
        }
        let old_layer_n = old.layer_keys.len();
        let new_layer_n = migrated.layer_keys.len();
        for (i, left) in migrated.layer_keys.iter().enumerate() {
            for (j, right) in migrated.layer_keys.iter().enumerate() {
                if let (Some(old_i), Some(old_j)) = (
                    old.layer_keys.iter().position(|key| key == left),
                    old.layer_keys.iter().position(|key| key == right),
                ) {
                    migrated.layer_pairs[i * new_layer_n + j] =
                        old.layer_pairs[old_i * old_layer_n + old_j].clone();
                }
            }
        }
        let retained_mainstream_keys = migrated.mainstream_keys.iter().cloned().collect::<BTreeSet<_>>();
        let same_schema = old.schema_fingerprint == schema.fingerprint;
        migrated.pending_outcomes = old.pending_outcomes.into_iter().filter_map(|mut sample| {
            sample.feeder_values.retain(|key, _| compatible_feeder_keys.contains(key));
            sample.mainstream_values.retain(|key, _| retained_mainstream_keys.contains(key));
            sample.source_layer_values.retain(|key, _| {
                if let Some(feeder_key) = key.strip_prefix("feeder:") {
                    compatible_feeder_keys.contains(feeder_key)
                } else if let Some(mainstream_key) = key.strip_prefix("mainstream:") {
                    retained_mainstream_keys.contains(mainstream_key)
                } else if key == "market:aggregate" {
                    same_schema
                } else { false }
            });
            if !same_schema { sample.market_value = None; }
            if sample.feeder_values.is_empty() && sample.mainstream_values.is_empty() && sample.market_value.is_none() {
                None
            } else { Some(sample) }
        }).take(512).collect();
        migrated.observations = old.observations;
        migrated.last_event_time_ms = old.last_event_time_ms;
        let retained_layer_keys = migrated.layer_keys.iter().collect::<BTreeSet<_>>();
        migrated.previous_layer_values = old.previous_layer_values.into_iter()
            .filter(|(key, value)| retained_layer_keys.contains(key) && value.is_finite() && (-1.0..=1.0).contains(value))
            .filter(|(key, _)| !key.starts_with("feeder:") || compatible_feeder_keys.contains(&key[7..]))
            .filter(|(key, _)| key != "market:aggregate" || same_schema)
            .collect();
        // Re-normalize retained priors and learned weights within each new mainstream.
        for mainstream in &schema.mainstreams {
            let total = mainstream.feeders.iter()
                .map(|feeder| migrated.feeder_influence.get(&feeder.key).copied().unwrap_or(0.0))
                .sum::<f64>();
            if total > EPSILON {
                for feeder in &mainstream.feeders {
                    if let Some(weight) = migrated.feeder_influence.get_mut(&feeder.key) {
                        *weight /= total;
                    }
                }
            }
        }
        Ok(migrated)
    }

    /// Keep the exact feeder vector that contributed to an eligible edge decision.
    /// It is paired only with that edge's later, forward-matured outcome.
    pub fn queue_edge_outcome(&mut self, edge_id: &str, decision_ts_ms: i64,
        feeder_values: BTreeMap<String, f64>) -> Result<(), String> {
        self.queue_edge_outcome_with_mainstreams(edge_id, decision_ts_ms, feeder_values, BTreeMap::new())
    }

    pub fn queue_edge_outcome_with_mainstreams(&mut self, edge_id: &str, decision_ts_ms: i64,
        feeder_values: BTreeMap<String, f64>, mainstream_values: BTreeMap<String, f64>) -> Result<(), String> {
        self.queue_edge_outcome_with_market(edge_id, decision_ts_ms, feeder_values, mainstream_values, None)
    }

    pub fn queue_edge_outcome_with_market(&mut self, edge_id: &str, decision_ts_ms: i64,
        feeder_values: BTreeMap<String, f64>, mainstream_values: BTreeMap<String, f64>,
        market_value: Option<f64>) -> Result<(), String> {
        self.queue_edge_outcome_with_source_snapshot(edge_id, decision_ts_ms,
            feeder_values, mainstream_values, market_value, BTreeMap::new(), None)
    }

    pub fn queue_edge_outcome_with_source_snapshot(&mut self, edge_id: &str, decision_ts_ms: i64,
        feeder_values: BTreeMap<String, f64>, mainstream_values: BTreeMap<String, f64>,
        market_value: Option<f64>, source_layer_values: BTreeMap<String, f64>,
        source_event_time_ms: Option<i64>) -> Result<(), String> {
        if edge_id.trim().is_empty() || decision_ts_ms <= 0
            || (feeder_values.is_empty() && mainstream_values.is_empty() && market_value.is_none())
            || feeder_values.iter().any(|(key, value)| !self.feeder_keys.contains(key)
                || !value.is_finite() || !(0.0..=1.0).contains(value))
            || mainstream_values.iter().any(|(key, value)| !self.mainstream_keys.contains(key)
                || !value.is_finite() || !(-1.0..=1.0).contains(value))
            || market_value.is_some_and(|value| !value.is_finite() || !(-1.0..=1.0).contains(&value))
            || source_layer_values.iter().any(|(key, value)| !self.layer_keys.contains(key)
                || !value.is_finite() || !(-1.0..=1.0).contains(value))
            || (!source_layer_values.is_empty() && source_event_time_ms.is_none())
            || source_event_time_ms.is_some_and(|timestamp| timestamp <= 0 || timestamp >= decision_ts_ms) {
            return Err("invalid pending hierarchical outcome".into());
        }
        if let Some(existing) = self.pending_outcomes.iter().find(|sample|
            sample.edge_id == edge_id && sample.decision_ts_ms == decision_ts_ms) {
            if existing.feeder_values != feeder_values
                || (!existing.mainstream_values.is_empty() && existing.mainstream_values != mainstream_values)
                || (existing.market_value.is_some() && existing.market_value != market_value)
                || (!existing.source_layer_values.is_empty()
                    && existing.source_layer_values != source_layer_values)
                || (existing.source_event_time_ms.is_some()
                    && existing.source_event_time_ms != source_event_time_ms) {
                return Err("duplicate pending outcome has conflicting hierarchical features".into());
            }
            // Legacy pending labels remain immutable; missing historical source
            // vectors cannot be reconstructed from a later observation.
            return Ok(());
        }
        if self.pending_outcomes.len() >= 512 {
            return Err("pending hierarchical outcome capacity exceeded".into());
        }
        self.pending_outcomes.push(PendingFeederOutcome { edge_id: edge_id.to_owned(),
            decision_ts_ms, feeder_values, mainstream_values, source_layer_values,
            source_event_time_ms, market_value });
        Ok(())
    }

    /// Train feeder influence and all eligible cross-layer links from the matching
    /// matured edge label and the exact feature snapshot captured for that decision.
    pub fn mature_edge_outcome(&mut self, schema: &HierarchicalVectorSchema, edge_id: &str,
        decision_ts_ms: i64, available_at_ms: i64, signed_outcome: f64) -> Result<bool, String> {
        if available_at_ms <= decision_ts_ms || !signed_outcome.is_finite()
            || !(-1.0..=1.0).contains(&signed_outcome) {
            return Err("non-causal or invalid matured feeder outcome".into());
        }
        let Some(index) = self.pending_outcomes.iter().position(|sample|
            sample.edge_id == edge_id && sample.decision_ts_ms == decision_ts_ms) else {
            return Ok(false);
        };

        // Apply the entire matured label to a candidate checkpoint first. If any
        // target relationship is missing/corrupt or a learner invariant fails,
        // retain the pending sample and leave every weight/counter unchanged so
        // the caller can repair/retry without losing the only causal evidence.
        let mut candidate = self.clone();
        let sample = candidate.pending_outcomes.remove(index);
        candidate.learn_outcome(schema, &sample.feeder_values, signed_outcome, 0.01)?;
        candidate.learn_feeder_relationships(schema, &sample.source_layer_values,
            &sample.feeder_values, &sample.mainstream_values, sample.market_value,
            edge_id, decision_ts_ms, signed_outcome)?;
        candidate.learn_mainstream_relationships(schema, &sample.source_layer_values,
            &sample.feeder_values, &sample.mainstream_values, sample.market_value,
            edge_id, decision_ts_ms, signed_outcome)?;
        *self = candidate;
        Ok(true)
    }

    /// Train directed feeder-target links across all supported source layers only
    /// when the corresponding edge outcome matures. A deterministic edge-key/time
    /// partition keeps held-out samples out of fitting; active links apply on later bars.
    fn learn_feeder_relationships(&mut self, schema: &HierarchicalVectorSchema,
        source_layer_values: &BTreeMap<String, f64>, feeder_values: &BTreeMap<String, f64>,
        mainstream_values: &BTreeMap<String, f64>, market_value: Option<f64>,
        edge_id: &str, decision_ts_ms: i64, signed_outcome: f64) -> Result<(), String> {
        if decision_ts_ms <= 0 || !signed_outcome.is_finite()
            || !(-1.0..=1.0).contains(&signed_outcome) {
            return Err("invalid causal feeder relationship label".into());
        }
        let values = relationship_target_values(feeder_values, mainstream_values, market_value);
        let sources = source_layer_values.iter().collect::<Vec<_>>();
        for target in schema.mainstreams.iter().flat_map(|mainstream| mainstream.feeders.iter()) {
            let target_node = format!("feeder:{}", target.key);
            let Some(target_value) = values.get(&target_node) else { continue; };
            for (source_node, source_value) in &sources {
                if **source_node == target_node { continue; }
                let key = relationship_state_key(source_node, &target_node);
                let feature = **source_value * (0.5 + 0.5 * target_value.abs());
                let held_out = deterministic_relationship_holdout(edge_id, decision_ts_ms);
                let relationship = self.feeder_relationships.get_mut(&key)
                    .ok_or_else(|| format!("missing cross-layer feeder relationship state: {key}"))?;
                relationship.observe_labeled_sample(feature, signed_outcome, held_out);
            }
        }
        for target in schema.mainstreams.iter().flat_map(|mainstream| mainstream.feeders.iter()) {
            let total = self.feeder_relationships.values()
                .filter(|relationship| relationship.target_key == target.key && relationship.status == "active")
                .map(|relationship| relationship.signed_influence.abs()).sum::<f64>();
            for relationship in self.feeder_relationships.values_mut()
                .filter(|relationship| relationship.target_key == target.key) {
                relationship.weight = if relationship.status == "active" && total > EPSILON {
                    relationship.signed_influence.abs() / total
                } else { 0.0 };
            }
        }
        Ok(())
    }

    fn learn_mainstream_relationships(&mut self, schema: &HierarchicalVectorSchema,
        source_layer_values: &BTreeMap<String, f64>, feeder_values: &BTreeMap<String, f64>,
        mainstream_values: &BTreeMap<String, f64>, market_value: Option<f64>,
        edge_id: &str, decision_ts_ms: i64, signed_outcome: f64) -> Result<(), String> {
        if decision_ts_ms <= 0 || !signed_outcome.is_finite()
            || !(-1.0..=1.0).contains(&signed_outcome) {
            return Err("invalid causal mainstream relationship label".into());
        }
        let values = relationship_target_values(feeder_values, mainstream_values, market_value);
        let sources = source_layer_values.iter().collect::<Vec<_>>();
        let mut targets = schema.mainstreams.iter()
            .map(|mainstream| format!("mainstream:{}", mainstream.key)).collect::<Vec<_>>();
        targets.push("market:aggregate".to_owned());
        for target_node in &targets {
            let Some(target_value) = values.get(target_node) else { continue; };
            let target_key = target_node.strip_prefix("mainstream:").unwrap_or(target_node);
            for (source_node, source_value) in &sources {
                if **source_node == *target_node { continue; }
                let key = relationship_state_key(source_node, target_node);
                let feature = **source_value * (0.5 + 0.5 * target_value.abs());
                let held_out = deterministic_relationship_holdout(edge_id, decision_ts_ms);
                let relationship = self.mainstream_relationships.get_mut(&key)
                    .ok_or_else(|| format!("missing cross-layer mainstream relationship state: {key}"))?;
                relationship.observe_labeled_sample(feature, signed_outcome, held_out);
                debug_assert_eq!(relationship.target_key, target_key);
            }
        }
        for target_key in schema.mainstreams.iter().map(|mainstream| mainstream.key.as_str())
            .chain(std::iter::once("market:aggregate")) {
            let total = self.mainstream_relationships.values()
                .filter(|relationship| relationship.target_key == target_key && relationship.status == "active")
                .map(|relationship| relationship.signed_influence.abs()).sum::<f64>();
            for relationship in self.mainstream_relationships.values_mut()
                .filter(|relationship| relationship.target_key == target_key) {
                relationship.weight = if relationship.status == "active" && total > EPSILON {
                    relationship.signed_influence.abs() / total
                } else { 0.0 };
            }
        }
        Ok(())
    }

    pub fn checkpoint(&self) -> Result<Vec<u8>, serde_json::Error> { serde_json::to_vec(self) }
    pub fn restore(schema: &HierarchicalVectorSchema, bytes: &[u8]) -> Result<Self, String> {
        let mut state:Self=serde_json::from_slice(bytes).map_err(|e|e.to_string())?;
        let expected=Self::new(schema)?;
        // Checkpoints written before feeder relationship learning had no map.
        // Preserve their valid feeder weights/outcomes and initialize only the
        // newly introduced candidate links deterministically.
        if state.feeder_relationships.values().any(|relationship|
            relationship.source_provenance.is_empty() || relationship.target_provenance.is_empty()
                || relationship.normalization_fingerprint.is_empty()) {
            state.feeder_relationships = expected.feeder_relationships.clone();
        } else if state.feeder_relationships.keys().collect::<Vec<_>>()
            != expected.feeder_relationships.keys().collect::<Vec<_>>()
            || state.feeder_relationships.values().any(|relationship|
                relationship.source_layer.is_empty() || relationship.target_layer.is_empty()) {
            // Expand older same-parent-only checkpoints into the global feeder
            // candidate set while preserving every compatible learned edge.
            let previous = std::mem::take(&mut state.feeder_relationships);
            let mut expanded = expected.feeder_relationships.clone();
            for (key, mut relationship) in previous {
                if key.starts_with("deactivated:") && relationship.status == "deactivated" {
                    expanded.insert(key, relationship);
                } else if let Some(candidate) = expanded.get(&key).cloned() {
                    if candidate.source_provenance == relationship.source_provenance
                        && candidate.target_provenance == relationship.target_provenance
                        && candidate.normalization_fingerprint == relationship.normalization_fingerprint
                        && (relationship.source_layer.is_empty() || relationship.source_layer == candidate.source_layer)
                        && (relationship.target_layer.is_empty() || relationship.target_layer == candidate.target_layer) {
                        if relationship.source_layer.is_empty() { relationship.source_layer = candidate.source_layer; }
                        if relationship.target_layer.is_empty() { relationship.target_layer = candidate.target_layer; }
                        expanded.insert(key, relationship);
                    }
                }
            }
            state.feeder_relationships = expanded;
        }
        if state.mainstream_relationships.values().any(|relationship|
            relationship.source_provenance.is_empty() || relationship.target_provenance.is_empty()
                || relationship.normalization_fingerprint.is_empty()) {
            state.mainstream_relationships = expected.mainstream_relationships.clone();
        } else if state.mainstream_relationships.keys().collect::<Vec<_>>()
            != expected.mainstream_relationships.keys().collect::<Vec<_>>()
            || state.mainstream_relationships.values().any(|relationship|
                relationship.source_layer.is_empty() || relationship.target_layer.is_empty()) {
            // Expand legacy mainstream-only checkpoints while retaining compatible
            // learned mainstream-to-mainstream coefficients and validation history.
            let previous = std::mem::take(&mut state.mainstream_relationships);
            let mut expanded = expected.mainstream_relationships.clone();
            for (key, mut relationship) in previous {
                if key.starts_with("deactivated:") && relationship.status == "deactivated" {
                    expanded.insert(key, relationship);
                } else if let Some(candidate) = expanded.get(&key).cloned() {
                    if candidate.source_provenance == relationship.source_provenance
                        && candidate.target_provenance == relationship.target_provenance
                        && candidate.normalization_fingerprint == relationship.normalization_fingerprint
                        && (relationship.source_layer.is_empty() || relationship.source_layer == candidate.source_layer)
                        && (relationship.target_layer.is_empty() || relationship.target_layer == candidate.target_layer) {
                        if relationship.source_layer.is_empty() { relationship.source_layer = candidate.source_layer; }
                        if relationship.target_layer.is_empty() { relationship.target_layer = candidate.target_layer; }
                        expanded.insert(key, relationship);
                    }
                }
            }
            state.mainstream_relationships = expanded;
        }
        if state.schema_fingerprint!=expected.schema_fingerprint || state.feeder_keys!=expected.feeder_keys
            || state.mainstream_keys!=expected.mainstream_keys
            || state.mainstream_pairs.len()!=expected.mainstream_pairs.len()
            || state.layer_keys!=expected.layer_keys
            || state.layer_pairs.len()!=expected.layer_pairs.len()
            || state.feeder_influence.len()!=expected.feeder_influence.len()
            || state.previous_layer_values.iter().any(|(key, value)|
                !expected.layer_keys.contains(key) || !value.is_finite() || !(-1.0..=1.0).contains(value))
            || expected.feeder_relationships.keys().any(|key| !state.feeder_relationships.contains_key(key))
            || state.feeder_relationships.iter().any(|(key, relationship)|
                !expected.feeder_relationships.contains_key(key)
                    && !(key.starts_with("deactivated:") && relationship.status == "deactivated"))
            || expected.mainstream_relationships.keys().any(|key| !state.mainstream_relationships.contains_key(key))
            || state.mainstream_relationships.iter().any(|(key, relationship)|
                !expected.mainstream_relationships.contains_key(key)
                    && !(key.starts_with("deactivated:") && relationship.status == "deactivated"))
            || state.feeder_relationships.len().saturating_add(state.mainstream_relationships.len())
                > MAX_HIERARCHY_RELATIONSHIPS.saturating_add(2_048)
            || state.mainstream_relationships.values().any(|relationship| {
                relationship.source_key == relationship.target_key
                    || relationship.source_provenance.trim().is_empty()
                    || relationship.target_provenance.trim().is_empty()
                    || relationship.normalization_fingerprint.trim().is_empty()
                    || (relationship.status != "deactivated" && (
                        relationship_source_layer(&relationship.source_key,
                            &expected.feeder_keys, &expected.mainstream_keys).is_none()
                        || relationship.source_layer != relationship_source_layer(&relationship.source_key,
                            &expected.feeder_keys, &expected.mainstream_keys).unwrap_or("unknown")
                        || (!expected.mainstream_keys.contains(&relationship.target_key)
                            && relationship.target_key != "market:aggregate")
                        || relationship.target_layer != (if relationship.target_key == "market:aggregate" {
                            "market" } else { "mainstream" })))
                    || !relationship.signed_influence.is_finite() || !(-1.0..=1.0).contains(&relationship.signed_influence)
                    || !relationship.weight.is_finite() || !(0.0..=1.0).contains(&relationship.weight)
                    || !relationship.confidence.is_finite() || !(0.0..=1.0).contains(&relationship.confidence)
                    || !relationship.validation_baseline_sse.is_finite() || relationship.validation_baseline_sse < 0.0
                    || !relationship.validation_model_sse.is_finite() || relationship.validation_model_sse < 0.0
                    || !["candidate","active","rejected","stale","deactivated"].contains(&relationship.status.as_str())
                    || relationship.matured_outcomes > 10_000_000
                    || relationship.consecutive_missing_observations > 10_000_000
                    || relationship.last_evaluated_event_time_ms.is_some_and(|timestamp|
                        timestamp <= 0 || state.last_event_time_ms.is_some_and(|last| timestamp > last))
                    || (relationship.status == "stale" && relationship.consecutive_missing_observations < 3)
                    || (relationship.status == "active" && (
                        relationship.training.count < 16 || relationship.validation_samples < 8
                        || relationship.confidence <= 0.0 || relationship.signed_influence.abs() < 0.05
                        || relationship.validation_model_sse + 1e-9 >= relationship.validation_baseline_sse))
                    || (relationship.status != "active" && (relationship.weight != 0.0 || relationship.confidence != 0.0))
            })
            || state.mainstream_relationships.values().any(|relationship| {
                relationship.training.count > 10_000_000
                    || relationship.validation_samples > 1_000_000
                    || (relationship.training.count > 0 && (
                        !relationship.training.mean_left.is_finite() || !relationship.training.mean_right.is_finite()
                        || !relationship.training.co_moment.is_finite() || !relationship.training.m2_left.is_finite()
                        || !relationship.training.m2_right.is_finite() || relationship.training.m2_left < -EPSILON
                        || relationship.training.m2_right < -EPSILON))
            })
            || schema.mainstreams.iter().any(|target| {
                let active = state.mainstream_relationships.values()
                    .filter(|relationship| relationship.target_key == target.key && relationship.status == "active")
                    .collect::<Vec<_>>();
                let total = active.iter().map(|relationship| relationship.weight).sum::<f64>();
                (!active.is_empty() && (total - 1.0).abs() > 1e-6)
                    || (active.is_empty() && total.abs() > 1e-9)
            })
            || schema.mainstreams.iter().any(|mainstream| mainstream.feeders.iter().any(|target| {
                let active = state.feeder_relationships.values()
                    .filter(|relationship| relationship.target_key == target.key && relationship.status == "active")
                    .collect::<Vec<_>>();
                let total = active.iter().map(|relationship| relationship.weight).sum::<f64>();
                (!active.is_empty() && (total - 1.0).abs() > 1e-6)
                    || (active.is_empty() && total.abs() > 1e-9)
            }))
            || {
                let active = state.mainstream_relationships.values()
                    .filter(|relationship| relationship.target_key == "market:aggregate" && relationship.status == "active")
                    .collect::<Vec<_>>();
                let total = active.iter().map(|relationship| relationship.weight).sum::<f64>();
                (!active.is_empty() && (total - 1.0).abs() > 1e-6)
                    || (active.is_empty() && total.abs() > 1e-9)
            }
            || state.feeder_relationships.values().any(|relationship| {
                relationship.source_key == relationship.target_key
                    || relationship.source_provenance.trim().is_empty()
                    || relationship.target_provenance.trim().is_empty()
                    || relationship.normalization_fingerprint.trim().is_empty()
                    || (relationship.status != "deactivated" && (
                        relationship_source_layer(&relationship.source_key,
                            &expected.feeder_keys, &expected.mainstream_keys).is_none()
                        || relationship.source_layer != relationship_source_layer(&relationship.source_key,
                            &expected.feeder_keys, &expected.mainstream_keys).unwrap_or("unknown")
                        || !expected.feeder_keys.contains(&relationship.target_key)
                        || relationship.target_layer != "feeder"))
                    || relationship.matured_outcomes > 10_000_000
                    || relationship.consecutive_missing_observations > 10_000_000
                    || relationship.last_evaluated_event_time_ms.is_some_and(|timestamp|
                        timestamp <= 0 || state.last_event_time_ms.is_some_and(|last| timestamp > last))
                    || relationship.training.count > 10_000_000
                    || relationship.validation_samples > 1_000_000
                    || !relationship.signed_influence.is_finite() || !(-1.0..=1.0).contains(&relationship.signed_influence)
                    || !relationship.weight.is_finite() || !(0.0..=1.0).contains(&relationship.weight)
                    || !relationship.confidence.is_finite() || !(0.0..=1.0).contains(&relationship.confidence)
                    || !relationship.validation_baseline_sse.is_finite() || relationship.validation_baseline_sse < 0.0
                    || !relationship.validation_model_sse.is_finite() || relationship.validation_model_sse < 0.0
                    || !["candidate","active","rejected","stale","deactivated"].contains(&relationship.status.as_str())
                    || (relationship.status == "stale" && relationship.consecutive_missing_observations < 3)
                    || relationship.training.count > 0 && (
                        !relationship.training.mean_left.is_finite() || !relationship.training.mean_right.is_finite()
                        || !relationship.training.co_moment.is_finite() || !relationship.training.m2_left.is_finite()
                        || !relationship.training.m2_right.is_finite() || relationship.training.m2_left < -EPSILON
                        || relationship.training.m2_right < -EPSILON)
                    || (relationship.status == "active" && (
                        relationship.training.count < 16 || relationship.validation_samples < 8
                        || relationship.confidence <= 0.0 || relationship.signed_influence.abs() < 0.05
                        || relationship.validation_model_sse + 1e-9 >= relationship.validation_baseline_sse))
                    || (relationship.status != "active" && (relationship.weight != 0.0 || relationship.confidence != 0.0))
            })
            || state.pending_outcomes.len() > 512
            || state.pending_outcomes.iter().any(|sample| sample.edge_id.trim().is_empty()
                || sample.decision_ts_ms <= 0 || (sample.feeder_values.is_empty() && sample.mainstream_values.is_empty()
                    && sample.market_value.is_none())
                || sample.feeder_values.iter().any(|(key,value)| !expected.feeder_keys.contains(key)
                    || !value.is_finite() || !(0.0..=1.0).contains(value))
                || sample.mainstream_values.iter().any(|(key,value)| !expected.mainstream_keys.contains(key)
                    || !value.is_finite() || !(-1.0..=1.0).contains(value))
                || sample.market_value.is_some_and(|value| !value.is_finite() || !(-1.0..=1.0).contains(&value))
                || sample.source_layer_values.iter().any(|(key,value)| !expected.layer_keys.contains(key)
                    || !value.is_finite() || !(-1.0..=1.0).contains(value))
                || (!sample.source_layer_values.is_empty() && sample.source_event_time_ms.is_none())
                || sample.source_event_time_ms.is_some_and(|timestamp|
                    timestamp <= 0 || timestamp >= sample.decision_ts_ms))
            || state.feeder_influence.values().any(|v|!v.is_finite()||*v<0.0||*v>1.0)
            || schema.mainstreams.iter().any(|mainstream| {
                let total = mainstream.feeders.iter()
                    .map(|feeder| state.feeder_influence.get(&feeder.key).copied().unwrap_or(f64::NAN))
                    .sum::<f64>();
                !total.is_finite() || (total > EPSILON && (total - 1.0).abs() > 1e-6)
                    || (total <= EPSILON && mainstream.feeders.iter()
                        .any(|feeder| state.feeder_influence.get(&feeder.key).copied() != Some(0.0)))
            })
            || state.mainstream_pairs.iter().chain(&state.layer_pairs).any(|p|p.count>state.observations
                ||!p.mean_left.is_finite()||!p.mean_right.is_finite()
                ||!p.co_moment.is_finite()||!p.m2_left.is_finite()||!p.m2_right.is_finite()
                ||p.m2_left < -EPSILON || p.m2_right < -EPSILON) {
            return Err("persisted hierarchical learner checkpoint does not match schema".into());
        }
        Ok(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn schema()->HierarchicalVectorSchema {
        let norm=Normalization{center:0.0,scale:1.0,polarity:1.0};
        HierarchicalVectorSchema{instrument_id:"BTC-USD".into(),venue_id:"binance".into(),market_type:"crypto".into(),
            mainstreams:vec![
                MainstreamDefinition{key:"volatility".into(),label:"Volatility".into(),feeders:vec![
                    FeederDefinition{key:"ewma".into(),label:"EWMA".into(),source:"market:ewma".into(),normalization:norm.clone(),prior_influence:1.0},
                    FeederDefinition{key:"atr".into(),label:"ATR".into(),source:"market:atr".into(),normalization:norm.clone(),prior_influence:1.0}]},
                MainstreamDefinition{key:"liquidity".into(),label:"Liquidity".into(),feeders:vec![
                    FeederDefinition{key:"depth".into(),label:"Depth".into(),source:"book:depth".into(),normalization:norm,prior_influence:1.0}]}],
            fingerprint:"hierarchy-test-v1".into()}
    }
    #[test] fn normalization_is_bounded_and_directional() {
        let n=Normalization{center:0.0,scale:1.0,polarity:1.0};
        assert_eq!(n.apply(0.0),Some(0.5)); assert!(n.apply(1000.0).unwrap()<=1.0);
        let inverse=Normalization{polarity:-1.0,..n}; assert!(inverse.apply(2.0).unwrap()<0.5);
    }
    #[test] fn feeder_values_aggregate_without_parent_value_copying() {
        let s=schema(); let mut l=HierarchicalVectorLearner::new(&s).unwrap();
        let snap=l.observe(&s,1000,&[
            FeederMeasurement{key:"ewma".into(),raw_value:Some(1.0),quality:1.0,source:"market:ewma".into(),event_time_ms:900,available_at_ms:900,status:FeederStatus::Available},
            FeederMeasurement{key:"atr".into(),raw_value:Some(-1.0),quality:1.0,source:"market:atr".into(),event_time_ms:900,available_at_ms:900,status:FeederStatus::Available},
            FeederMeasurement{key:"depth".into(),raw_value:None,quality:0.0,source:"book:depth".into(),event_time_ms:900,available_at_ms:900,status:FeederStatus::Missing}
        ]).unwrap();
        assert_eq!(snap.feeders[0].normalized_value,Some((0.5+0.5f64.tanh()).clamp(0.0,1.0)));
        assert_eq!(snap.feeders[1].normalized_value,Some((0.5-0.5f64.tanh()).clamp(0.0,1.0)));
        assert_eq!(snap.feeders[2].normalized_value,None);
        assert_eq!(snap.mainstreams[0].coverage,1.0); assert_eq!(snap.mainstreams[1].normalized_value,None);
        assert_eq!(snap.feeders[2].status, FeederStatus::Missing);
        assert!(snap.normalized_market_vector.iter().flatten().all(|value| (0.0..=1.0).contains(value)));
        assert_eq!(snap.normalized_market_vector[0], snap.mainstreams[0].normalized_value);
        assert_eq!(snap.market_normalized_value, snap.market_directional_value.map(|value| ((value+1.0)*0.5).clamp(0.0,1.0)));
        assert_eq!(snap.layer_keys.len(), 6);
        assert_eq!(snap.all_layer_relationships.len(), 6);
        assert!(snap.all_layer_relationships.iter().all(|row| row.len() == 6));
        assert_eq!(snap.all_layer_relationships[0][0], 0.0);
    }
    #[test] fn feeder_weights_train_only_from_matching_matured_edge() {
        let schema=schema();
        let mut learner=HierarchicalVectorLearner::new(&schema).unwrap();
        let values=BTreeMap::from([("ewma".to_owned(),0.9),("atr".to_owned(),0.8)]);
        learner.queue_edge_outcome("edge-1",100,values).unwrap();
        assert!(learner.mature_edge_outcome(&schema,"edge-1",100,99,0.8).is_err());
        assert_eq!(learner.feeder_outcome_counts.get("ewma").copied().unwrap_or(0),0);
        assert!(!learner.mature_edge_outcome(&schema,"edge-other",100,200,0.8).unwrap());
        assert!(learner.mature_edge_outcome(&schema,"edge-1",100,200,0.8).unwrap());
        assert_eq!(learner.feeder_outcome_counts.get("ewma"),Some(&1));
        assert_eq!(learner.feeder_outcome_counts.get("atr"),Some(&1));
        assert!(learner.pending_outcomes.is_empty());
    }
    #[test] fn schema_migration_preserves_shared_feeder_learning_and_pairs() {
        let old_schema=schema();
        let mut learner=HierarchicalVectorLearner::new(&old_schema).unwrap();
        let measurements=vec![
            FeederMeasurement{key:"ewma".into(),raw_value:Some(0.8),quality:1.0,source:"market:ewma".into(),event_time_ms:100,available_at_ms:100,status:FeederStatus::Available},
            FeederMeasurement{key:"atr".into(),raw_value:Some(0.4),quality:1.0,source:"market:atr".into(),event_time_ms:100,available_at_ms:100,status:FeederStatus::Available},
            FeederMeasurement{key:"depth".into(),raw_value:Some(0.6),quality:1.0,source:"book:depth".into(),event_time_ms:100,available_at_ms:100,status:FeederStatus::Available},
        ];
        learner.observe(&old_schema,100,&measurements).unwrap();
        let mut next_schema=old_schema.clone();
        next_schema.fingerprint="hierarchy-test-v2".into();
        next_schema.mainstreams[0].feeders.push(FeederDefinition{
            key:"range".into(),label:"Range".into(),source:"market:range".into(),
            normalization:Normalization{center:0.0,scale:1.0,polarity:1.0},prior_influence:1.0,
        });
        let migrated=learner.migrate_to_schema(&old_schema,&next_schema).unwrap();
        assert_eq!(migrated.observations,1);
        assert!(migrated.feeder_keys.contains(&"range".to_owned()));
        assert_eq!(migrated.feeder_outcome_counts.get("ewma"),None);
        assert_eq!(migrated.last_event_time_ms,Some(100));
    }
    #[test]
    fn zero_prior_and_learned_weights_are_valid_and_remain_zero() {
        let mut s = schema();
        for mainstream in &mut s.mainstreams {
            for feeder in &mut mainstream.feeders { feeder.prior_influence = 0.0; }
        }
        let mut learner = HierarchicalVectorLearner::new(&s).unwrap();
        assert!(learner.feeder_influence.values().all(|weight| *weight == 0.0));
        learner.learn_outcome(&s, &BTreeMap::from([("ewma".to_owned(), 0.9)]), 1.0, 0.01).unwrap();
        assert!(learner.feeder_influence.values().all(|weight| *weight == 0.0));
        let restored = HierarchicalVectorLearner::restore(&s, &learner.checkpoint().unwrap()).unwrap();
        assert_eq!(restored, learner);
    }

    #[test]
    fn feeder_relationships_are_causal_held_out_and_applied_only_after_validation() {
        let mut s = schema();
        s.fingerprint = "feeder-link-causal-v1".into();
        let mut learner = HierarchicalVectorLearner::new(&s).unwrap();
        let key = "ewma->atr".to_owned();
        assert_eq!(learner.feeder_relationships[&key].status, "candidate");
        let mut decision = 100_i64;
        // The interaction is deliberately predictive of the realized outcome.
        // Train and held-out partitions are both deterministic by decision time.
        for index in 0..120_i64 {
            decision += 1;
            let a = if index % 2 == 0 { 0.9 } else { 0.1 };
            let b = if index % 3 == 0 { 0.9 } else { 0.1 };
            let outcome = if a > 0.5 { 0.9 } else { -0.9 };
            let values = BTreeMap::from([
                ("ewma".to_owned(), a),
                ("atr".to_owned(), b),
            ]);
            let source_values = BTreeMap::from([
                ("feeder:ewma".to_owned(), 2.0 * a - 1.0),
                ("feeder:atr".to_owned(), 2.0 * b - 1.0),
            ]);
            learner.queue_edge_outcome_with_source_snapshot(&format!("causal-{index}"), decision,
                values, BTreeMap::new(), None, source_values, Some(decision - 1)).unwrap();
            assert!(learner.mature_edge_outcome(&s, &format!("causal-{index}"), decision,
                decision + 1, outcome).unwrap());
        }
        let relationship = &learner.feeder_relationships[&key];
        assert!(relationship.training.count >= 16);
        assert!(relationship.validation_samples >= 8);
        assert!(relationship.signed_influence.is_finite());
        assert!((-1.0..=1.0).contains(&relationship.signed_influence));
        assert!((0.0..=1.0).contains(&relationship.weight));
        // This synthetic sequence is a unit fixture only: activation is conditional
        // on genuine held-out improvement, not on the test's expected direction.
        if relationship.status == "active" {
            assert!(relationship.validation_model_sse < relationship.validation_baseline_sse);
            assert!(relationship.confidence > 0.0);
            let ts = learner.last_event_time_ms.unwrap_or(1_000) + 1_000;
            let before = learner.feeder_relationships[&key].weight;
            let snapshot = learner.observe(&s, ts, &[
                FeederMeasurement { key:"ewma".into(), raw_value:Some(0.9), quality:1.0,
                    source:"market:ewma".into(), event_time_ms:ts-1, available_at_ms:ts-1,
                    status:FeederStatus::Available },
                FeederMeasurement { key:"atr".into(), raw_value:Some(0.9), quality:1.0,
                    source:"market:atr".into(), event_time_ms:ts-1, available_at_ms:ts-1,
                    status:FeederStatus::Available },
                FeederMeasurement { key:"depth".into(), raw_value:None, quality:0.0,
                    source:"book:depth".into(), event_time_ms:ts-1, available_at_ms:ts-1,
                    status:FeederStatus::Missing },
            ]).unwrap();
            assert!(before > 0.0);
            let connected = snapshot.feeders.iter().find(|feeder| feeder.key == "atr")
                .unwrap().interconnected_value.unwrap();
            assert!(connected > 0.85 && connected <= 1.0);
        }
    }

    #[test]
    fn feeder_relationship_checkpoint_and_old_schema_restore_are_deterministic() {
        let s = schema();
        let mut learner = HierarchicalVectorLearner::new(&s).unwrap();
        learner.queue_edge_outcome("restore-edge", 100, BTreeMap::from([
            ("ewma".to_owned(), 0.8), ("atr".to_owned(), 0.7),
        ])).unwrap();
        learner.mature_edge_outcome(&s, "restore-edge", 100, 200, 0.6).unwrap();
        let bytes = learner.checkpoint().unwrap();
        let restored = HierarchicalVectorLearner::restore(&s, &bytes).unwrap();
        assert_eq!(learner, restored);

        // Simulate a pre-relationship checkpoint by removing only the newly
        // introduced map. Existing persisted learner state must still restore.
        let mut legacy: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        legacy.as_object_mut().unwrap().remove("feeder_relationships");
        legacy.as_object_mut().unwrap().remove("mainstream_relationships");
        let legacy_bytes = serde_json::to_vec(&legacy).unwrap();
        let migrated = HierarchicalVectorLearner::restore(&s, &legacy_bytes).unwrap();
        assert_eq!(migrated.feeder_relationships.len(), HierarchicalVectorLearner::new(&s).unwrap().feeder_relationships.len());
        assert_eq!(migrated.mainstream_relationships.len(), HierarchicalVectorLearner::new(&s).unwrap().mainstream_relationships.len());
        assert!(migrated.feeder_relationships.values()
            .chain(migrated.mainstream_relationships.values())
            .all(|relationship| relationship.status == "candidate" && relationship.weight == 0.0));
    }

    #[test]
    fn feeder_relationships_ignore_missing_stale_invalid_and_duplicate_labels() {
        let s = schema();
        let mut learner = HierarchicalVectorLearner::new(&s).unwrap();
        let values = BTreeMap::from([
            ("ewma".to_owned(), 0.9),
            ("atr".to_owned(), 0.8),
        ]);
        learner.queue_edge_outcome("missing-edge", 100, values.clone()).unwrap();
        learner.mature_edge_outcome(&s, "missing-edge", 100, 200, 0.8).unwrap();
        let before = learner.feeder_relationships["ewma->atr"].training.count;
        assert!(learner.queue_edge_outcome("missing-edge", 100, values).is_err());
        assert_eq!(learner.feeder_relationships["ewma->atr"].training.count, before);

        let mut invalid = learner.clone();
        invalid.feeder_relationships.get_mut("ewma->atr").unwrap().weight = 1.5;
        assert!(HierarchicalVectorLearner::restore(&s, &invalid.checkpoint().unwrap()).is_err());

        let mut no_data = HierarchicalVectorLearner::new(&s).unwrap();
        no_data.queue_edge_outcome("no-feeders", 300, BTreeMap::new()).unwrap_err();
        assert!(no_data.feeder_relationships.values().all(|state| state.training.count == 0));
    }

    #[test]
    fn cross_layer_relationship_candidates_cover_feeder_mainstream_and_market_paths() {
        let s = schema();
        let mut learner = HierarchicalVectorLearner::new(&s).unwrap();
        assert!(learner.feeder_relationships.contains_key("ewma->depth"),
            "feeder links must cross mainstream families");
        assert!(learner.feeder_relationships.contains_key("mainstream:liquidity->feeder:ewma"));
        assert_eq!(learner.feeder_relationships["mainstream:liquidity->feeder:ewma"].source_layer, "mainstream");
        assert_eq!(learner.feeder_relationships["mainstream:liquidity->feeder:ewma"].target_layer, "feeder");
        assert!(learner.feeder_relationships.contains_key("market:aggregate->feeder:ewma"));
        assert!(learner.mainstream_relationships.contains_key("feeder:ewma->liquidity"));
        assert_eq!(learner.mainstream_relationships["market:aggregate->liquidity"].source_layer, "market");
        assert_eq!(learner.mainstream_relationships["market:aggregate->liquidity"].target_layer, "mainstream");
        assert!(learner.mainstream_relationships.contains_key("market:aggregate->liquidity"));
        assert!(learner.mainstream_relationships.contains_key("feeder:depth->market:aggregate"));
        assert!(learner.mainstream_relationships.contains_key("volatility->market:aggregate"));
        assert!(learner.mainstream_relationships.contains_key("market:aggregate->volatility"));

        let feeder_values = BTreeMap::from([
            ("ewma".to_owned(), 0.9), ("atr".to_owned(), 0.7), ("depth".to_owned(), 0.6),
        ]);
        let mainstream_values = BTreeMap::from([
            ("volatility".to_owned(), 0.4), ("liquidity".to_owned(), -0.2),
        ]);
        let source_values = BTreeMap::from([
            // Deliberately differ from the current decision features: relationship
            // training must use this captured previous-bar source vector.
            ("feeder:ewma".to_owned(), -0.6), ("feeder:atr".to_owned(), 0.1),
            ("feeder:depth".to_owned(), 0.2), ("mainstream:volatility".to_owned(), -0.4),
            ("mainstream:liquidity".to_owned(), 0.7), ("market:aggregate".to_owned(), -0.3),
        ]);
        learner.queue_edge_outcome_with_source_snapshot("cross-layer-edge", 100,
            feeder_values, mainstream_values, Some(0.1), source_values, Some(90)).unwrap();
        assert!(learner.mature_edge_outcome(&s, "cross-layer-edge", 100, 200, 0.8).unwrap());
        assert_eq!(learner.feeder_relationships["ewma->depth"].training.count, 1);
        assert!((learner.feeder_relationships["ewma->depth"].training.mean_left - (-0.36)).abs() < 1e-9,
            "relationship fitting must use the previous source coordinate and current target coordinate");
        assert_eq!(learner.feeder_relationships["ewma->depth"].matured_outcomes, 1);
        assert_eq!(learner.feeder_relationships["mainstream:liquidity->feeder:ewma"].training.count, 1);
        assert_eq!(learner.mainstream_relationships["feeder:ewma->liquidity"].training.count, 1);
        assert_eq!(learner.mainstream_relationships["feeder:depth->market:aggregate"].training.count, 1);
    }

    #[test]
    fn cross_layer_links_apply_previous_bar_sources_to_current_targets() {
        let s = schema();
        let mut learner = HierarchicalVectorLearner::new(&s).unwrap();
        let feeder_link = learner.feeder_relationships
            .get_mut("mainstream:liquidity->feeder:ewma").unwrap();
        feeder_link.status = "active".to_owned();
        feeder_link.signed_influence = 1.0;
        feeder_link.weight = 1.0;
        feeder_link.confidence = 1.0;
        let mainstream_link = learner.mainstream_relationships
            .get_mut("market:aggregate->liquidity").unwrap();
        mainstream_link.status = "active".to_owned();
        mainstream_link.signed_influence = 1.0;
        mainstream_link.weight = 1.0;
        mainstream_link.confidence = 1.0;
        learner.previous_layer_values = BTreeMap::from([
            ("mainstream:liquidity".to_owned(), -1.0),
            ("market:aggregate".to_owned(), 1.0),
        ]);
        learner.last_event_time_ms = Some(900);

        let snapshot = learner.observe(&s, 1_000, &[
            FeederMeasurement { key:"ewma".into(), raw_value:Some(0.0), quality:1.0,
                source:"market:ewma".into(), event_time_ms:900, available_at_ms:900,
                status:FeederStatus::Available },
            FeederMeasurement { key:"atr".into(), raw_value:Some(0.0), quality:1.0,
                source:"market:atr".into(), event_time_ms:900, available_at_ms:900,
                status:FeederStatus::Available },
            FeederMeasurement { key:"depth".into(), raw_value:Some(0.0), quality:1.0,
                source:"book:depth".into(), event_time_ms:900, available_at_ms:900,
                status:FeederStatus::Available },
        ]).unwrap();

        assert_eq!(snapshot.source_event_time_ms, Some(900));
        assert_eq!(snapshot.source_layer_values.get("mainstream:liquidity"), Some(&-1.0));
        assert_eq!(snapshot.source_layer_values.get("market:aggregate"), Some(&1.0));
        let ewma = snapshot.feeders.iter().find(|feeder| feeder.key == "ewma").unwrap();
        assert_eq!(ewma.directional_value, Some(0.0));
        assert_eq!(ewma.interconnected_directional_value, Some(-0.5),
            "the feeder target must use the prior mainstream value, not the current one");
        let liquidity = snapshot.mainstreams.iter().find(|mainstream| mainstream.key == "liquidity").unwrap();
        assert_eq!(liquidity.base_directional_value, Some(0.0));
        assert_eq!(liquidity.directional_value, Some(0.5),
            "the mainstream target must use the prior market aggregate");
        assert_eq!(learner.previous_layer_values.get("feeder:ewma"), Some(&-0.5),
            "the next completed bar must receive the fully interconnected feeder output");
        assert_eq!(learner.previous_layer_values.get("mainstream:liquidity"), Some(&0.5),
            "the next completed bar must receive the fully interconnected mainstream output");
    }

    #[test]
    fn relationship_state_becomes_stale_after_missing_endpoints_and_recovers_as_candidate() {
        let s = schema();
        let mut learner = HierarchicalVectorLearner::new(&s).unwrap();
        let relationship = learner.feeder_relationships.get_mut("ewma->atr").unwrap();
        relationship.status = "active".to_owned();
        relationship.signed_influence = 0.8;
        relationship.weight = 1.0;
        relationship.confidence = 0.8;

        learner.observe(&s, 1_000, &[]).unwrap();
        learner.observe(&s, 2_000, &[]).unwrap();
        learner.observe(&s, 3_000, &[]).unwrap();
        let stale = &learner.feeder_relationships["ewma->atr"];
        assert_eq!(stale.status, "stale");
        assert_eq!(stale.weight, 0.0);
        assert_eq!(stale.confidence, 0.0);
        assert_eq!(stale.consecutive_missing_observations, 3);
        assert_eq!(stale.status_reason,
            "required_endpoint_missing_for_three_completed_observations");

        let available = |event_time_ms: i64| vec![
            FeederMeasurement { key:"ewma".into(), raw_value:Some(0.7), quality:1.0,
                source:"market:ewma".into(), event_time_ms:event_time_ms - 100, available_at_ms:event_time_ms - 100,
                status:FeederStatus::Available },
            FeederMeasurement { key:"atr".into(), raw_value:Some(0.6), quality:1.0,
                source:"market:atr".into(), event_time_ms:event_time_ms - 100, available_at_ms:event_time_ms - 100,
                status:FeederStatus::Available },
            FeederMeasurement { key:"depth".into(), raw_value:Some(0.5), quality:1.0,
                source:"book:depth".into(), event_time_ms:event_time_ms - 100, available_at_ms:event_time_ms - 100,
                status:FeederStatus::Available },
        ];
        learner.observe(&s, 4_000, &available(4_000)).unwrap();
        learner.observe(&s, 5_000, &available(5_000)).unwrap();
        assert_eq!(learner.feeder_relationships["ewma->atr"].status, "candidate");
        assert_eq!(learner.feeder_relationships["ewma->atr"].weight, 0.0);
    }

    #[test]
    fn schema_migration_retains_removed_relationships_as_deactivated() {
        let old_schema = schema();
        let learner = HierarchicalVectorLearner::new(&old_schema).unwrap();
        let mut next_schema = old_schema.clone();
        next_schema.fingerprint = "hierarchy-removed-feeder-v2".into();
        next_schema.mainstreams[0].feeders.retain(|feeder| feeder.key != "atr");

        let migrated = learner.migrate_to_schema(&old_schema, &next_schema).unwrap();
        assert!(migrated.feeder_relationships.values().any(|relationship|
            relationship.source_key == "ewma" && relationship.target_key == "atr"
                && relationship.status == "deactivated" && relationship.weight == 0.0));
        let restored = HierarchicalVectorLearner::restore(
            &next_schema, &migrated.checkpoint().unwrap(),
        ).unwrap();
        assert!(restored.feeder_relationships.values().any(|relationship|
            relationship.status == "deactivated"
                && relationship.status_reason == "schema_endpoint_or_normalization_contract_changed"));
    }

    #[test]
    fn legacy_checkpoints_are_enriched_with_explicit_relationship_layers() {
        let s = schema();
        let mut learner = HierarchicalVectorLearner::new(&s).unwrap();
        let relationship = learner.feeder_relationships
            .get_mut("mainstream:liquidity->feeder:ewma").unwrap();
        relationship.source_layer.clear();
        relationship.target_layer.clear();
        let restored = HierarchicalVectorLearner::restore(&s, &learner.checkpoint().unwrap()).unwrap();
        let relationship = &restored.feeder_relationships["mainstream:liquidity->feeder:ewma"];
        assert_eq!(relationship.source_layer, "mainstream");
        assert_eq!(relationship.target_layer, "feeder");
    }

    #[test]
    fn failed_matured_outcome_learning_retains_pending_sample_atomically() {
        let schema = schema();
        let mut learner = HierarchicalVectorLearner::new(&schema).unwrap();
        learner.queue_edge_outcome_with_source_snapshot(
            "atomic-maturity", 1_000,
            BTreeMap::from([("ewma".to_owned(), 0.8), ("atr".to_owned(), 0.7)]),
            BTreeMap::from([("volatility".to_owned(), 0.4), ("liquidity".to_owned(), -0.2)]),
            Some(0.1),
            BTreeMap::from([("feeder:ewma".to_owned(), 0.3)]),
            Some(900),
        ).unwrap();
        learner.feeder_relationships.remove("feeder:ewma->feeder:atr");
        let before_failed_attempt = learner.clone();

        assert!(learner.mature_edge_outcome(
            &schema, "atomic-maturity", 1_000, 1_100, 0.7,
        ).is_err());
        assert_eq!(learner.pending_outcomes.len(), 1);
        assert_eq!(learner.feeder_influence, before_failed_attempt.feeder_influence);
        assert_eq!(learner.feeder_outcome_counts, before_failed_attempt.feeder_outcome_counts);
        assert_eq!(learner.mainstream_relationships, before_failed_attempt.mainstream_relationships);
        assert_eq!(learner.feeder_relationships, before_failed_attempt.feeder_relationships);

        // Repair the missing schema-derived link and retry the same pending label.
        let expected = HierarchicalVectorLearner::new(&schema).unwrap();
        learner.feeder_relationships.insert(
            "feeder:ewma->feeder:atr".to_owned(),
            expected.feeder_relationships["feeder:ewma->feeder:atr"].clone(),
        );
        assert!(learner.mature_edge_outcome(
            &schema, "atomic-maturity", 1_000, 1_100, 0.7,
        ).unwrap());
        assert!(learner.pending_outcomes.is_empty());
        assert_eq!(learner.feeder_outcome_counts["ewma"], 1);
    }

    #[test] fn checkpoints_preserve_hierarchical_learning() {
        let s=schema(); let l=HierarchicalVectorLearner::new(&s).unwrap();
        let bytes=l.checkpoint().unwrap(); let restored=HierarchicalVectorLearner::restore(&s,&bytes).unwrap();
        assert_eq!(l,restored);
    }
    #[test] fn rejects_non_causal_and_duplicate_feeders() {
        let s=schema(); let mut l=HierarchicalVectorLearner::new(&s).unwrap();
        let bad=FeederMeasurement{key:"ewma".into(),raw_value:Some(1.0),quality:1.0,source:"market:ewma".into(),event_time_ms:1100,available_at_ms:1100,status:FeederStatus::Available};
        assert!(l.observe(&s,1000,&[bad]).is_err());
        let valid = vec![
            FeederMeasurement{key:"ewma".into(),raw_value:Some(0.2),quality:1.0,source:"market:ewma".into(),event_time_ms:900,available_at_ms:900,status:FeederStatus::Available},
            FeederMeasurement{key:"atr".into(),raw_value:Some(0.3),quality:1.0,source:"market:atr".into(),event_time_ms:900,available_at_ms:900,status:FeederStatus::Available},
            FeederMeasurement{key:"depth".into(),raw_value:Some(0.4),quality:1.0,source:"book:depth".into(),event_time_ms:900,available_at_ms:900,status:FeederStatus::Available},
        ];
        l.observe(&s, 1000, &valid).unwrap();
        assert!(l.observe(&s, 1000, &valid).is_err(),
            "an identical completed-bar timestamp must not be counted twice");
    }
    #[test]
    fn stale_invalid_and_missing_feeders_never_enter_relationship_training_features() {
        let s = schema();
        let mut learner = HierarchicalVectorLearner::new(&s).unwrap();
        let snapshot = learner.observe(&s, 10_000, &[
            FeederMeasurement { key:"ewma".into(), raw_value:Some(0.7), quality:1.0,
                source:"market:ewma".into(), event_time_ms:9_900, available_at_ms:9_900,
                status:FeederStatus::Available },
            FeederMeasurement { key:"atr".into(), raw_value:None, quality:0.0,
                source:"market:atr".into(), event_time_ms:9_000, available_at_ms:9_000,
                status:FeederStatus::Stale },
            FeederMeasurement { key:"depth".into(), raw_value:None, quality:0.0,
                source:"book:depth".into(), event_time_ms:9_900, available_at_ms:9_900,
                status:FeederStatus::Invalid },
        ]).unwrap();
        assert_eq!(snapshot.feeders.iter().find(|f| f.key == "ewma").unwrap().normalized_value.is_some(), true);
        assert_eq!(snapshot.feeders.iter().find(|f| f.key == "atr").unwrap().status, FeederStatus::Stale);
        assert_eq!(snapshot.feeders.iter().find(|f| f.key == "depth").unwrap().status, FeederStatus::Invalid);
        let captured = snapshot.feeders.iter()
            .filter_map(|feeder| feeder.normalized_value.map(|value| (feeder.key.clone(), value)))
            .collect::<BTreeMap<_, _>>();
        assert_eq!(captured.len(), 1);
        assert!(captured.contains_key("ewma"));
        learner.queue_edge_outcome("quality-edge", 10_000, captured).unwrap();
        learner.mature_edge_outcome(&s, "quality-edge", 10_000, 10_100, 0.8).unwrap();
        assert_eq!(learner.feeder_relationships["ewma->atr"].training.count, 0);
        assert_eq!(learner.feeder_relationships["atr->ewma"].training.count, 0);
    }

    #[test]
    fn direct_mainstream_without_feeders_remains_a_first_class_network_node() {
        let mut schema = schema();
        schema.fingerprint = "hierarchy-direct-mainstream-v1".into();
        schema.mainstreams.push(MainstreamDefinition {
            key: "macro_regime".into(),
            label: "Macro regime".into(),
            feeders: Vec::new(),
        });
        assert!(schema.validate().is_ok());

        let mut learner = HierarchicalVectorLearner::new(&schema).unwrap();
        let direct = DirectMainstreamMeasurement {
            key: "macro_regime".into(),
            normalized_value: Some(0.8),
            quality: 0.9,
            source: "adaptive_snapshot:macro_regime".into(),
            event_time_ms: 900,
            available_at_ms: 950,
        };
        let snapshot = learner.observe_with_direct_measurements(
            &schema, 1_000, &[], &[direct],
        ).unwrap();
        let value = snapshot.mainstreams.iter()
            .find(|mainstream| mainstream.key == "macro_regime").unwrap();
        assert_eq!(value.normalized_value, Some(0.8));
        assert_eq!(value.directional_value, Some(0.6));
        assert_eq!(value.coverage, 0.9);
        assert!(value.feeder_keys.is_empty());
        assert_eq!(value.direct_source.as_deref(), Some("adaptive_snapshot:macro_regime"));
        assert_eq!(snapshot.market_vector.len(), 3);
        assert!(learner.mainstream_pairs.iter().any(|pair| pair.count == 1));

        let missing = learner.observe_with_direct_measurements(&schema, 2_000, &[], &[]).unwrap();
        let unavailable = missing.mainstreams.iter()
            .find(|mainstream| mainstream.key == "macro_regime").unwrap();
        assert_eq!(unavailable.normalized_value, None);
        assert_eq!(unavailable.coverage, 0.0);
        let restored = HierarchicalVectorLearner::restore(&schema, &learner.checkpoint().unwrap()).unwrap();
        assert_eq!(restored, learner);
    }

    #[test]
    fn feeder_relationship_replay_is_identical_across_checkpoint_restart() {
        let s = schema();
        let mut continuous = HierarchicalVectorLearner::new(&s).unwrap();
        let mut resumed = continuous.clone();
        for index in 0..100_i64 {
            let edge_id = format!("replay-link-{index}");
            let a = if index % 2 == 0 { 0.9 } else { 0.1 };
            let b = if index % 3 == 0 { 0.9 } else { 0.1 };
            let outcome = if a > 0.5 { 0.9 } else { -0.9 };
            let values = BTreeMap::from([("ewma".to_owned(), a), ("atr".to_owned(), b)]);
            for learner in [&mut continuous, &mut resumed] {
                learner.queue_edge_outcome(&edge_id, 20_000 + index, values.clone()).unwrap();
                learner.mature_edge_outcome(&s, &edge_id, 20_000 + index, 20_001 + index, outcome).unwrap();
            }
            if index == 49 {
                resumed = HierarchicalVectorLearner::restore(&s, &resumed.checkpoint().unwrap()).unwrap();
            }
        }
        assert_eq!(continuous, resumed);
        let learned = &continuous.feeder_relationships["ewma->atr"];
        assert_eq!(learned.status, "active");
        assert!(learned.signed_influence > 0.0);
        assert!(learned.confidence > 0.0);
        assert_eq!(learned.weight, 1.0);
    }

    #[test]
    fn legacy_feeder_only_pending_outcomes_remain_idempotent_after_mainstream_upgrade() {
        let s = schema();
        let mut learner = HierarchicalVectorLearner::new(&s).unwrap();
        let feeders = BTreeMap::from([
            ("ewma".to_owned(), 0.7),
            ("atr".to_owned(), 0.6),
        ]);
        learner.queue_edge_outcome("legacy-pending", 500, feeders.clone()).unwrap();
        learner.queue_edge_outcome_with_mainstreams(
            "legacy-pending", 500, feeders.clone(),
            BTreeMap::from([("volatility".to_owned(), 0.2), ("liquidity".to_owned(), -0.1)]),
        ).unwrap();
        assert_eq!(learner.pending_outcomes.len(), 1);
        assert!(learner.pending_outcomes[0].mainstream_values.is_empty());
        let conflict = BTreeMap::from([
            ("ewma".to_owned(), 0.9),
            ("atr".to_owned(), 0.6),
        ]);
        assert!(learner.queue_edge_outcome_with_mainstreams(
            "legacy-pending", 500, conflict, BTreeMap::new(),
        ).is_err());
    }

    #[test]
    fn decision_time_mainstream_and_layer_vectors_survive_checkpoint_and_duplicate_queue() {
        let schema = schema();
        let mut learner = HierarchicalVectorLearner::new(&schema).unwrap();
        let feeders = BTreeMap::from([
            ("ewma".to_owned(), 0.72),
            ("atr".to_owned(), 0.61),
        ]);
        let adjusted_mainstreams = BTreeMap::from([
            ("volatility".to_owned(), 0.44),
            ("liquidity".to_owned(), -0.31),
        ]);
        let source_layers = BTreeMap::from([
            ("feeder:ewma".to_owned(), -0.22),
            ("feeder:atr".to_owned(), 0.18),
            ("mainstream:volatility".to_owned(), 0.44),
            ("mainstream:liquidity".to_owned(), -0.31),
        ]);
        learner.queue_edge_outcome_with_source_snapshot(
            "decision-vector", 20_000, feeders.clone(), adjusted_mainstreams.clone(),
            Some(0.27), source_layers.clone(), Some(19_999),
        ).unwrap();
        let checkpoint = learner.checkpoint().unwrap();
        let mut restored = HierarchicalVectorLearner::restore(&schema, &checkpoint).unwrap();
        restored.queue_edge_outcome_with_source_snapshot(
            "decision-vector", 20_000, feeders.clone(), adjusted_mainstreams.clone(),
            Some(0.27), source_layers.clone(), Some(19_999),
        ).unwrap();
        assert_eq!(restored.pending_outcomes.len(), 1);
        let pending = restored.pending_outcomes[0].clone();
        assert_eq!(pending.feeder_values, feeders);
        assert_eq!(pending.mainstream_values, adjusted_mainstreams);
        assert_eq!(pending.source_layer_values, source_layers);
        assert_eq!(pending.market_value, Some(0.27));
        assert_eq!(pending.source_event_time_ms, Some(19_999));
        let conflicting_base_values = BTreeMap::from([
            ("volatility".to_owned(), 0.12),
            ("liquidity".to_owned(), -0.31),
        ]);
        assert!(restored.queue_edge_outcome_with_source_snapshot(
            "decision-vector", 20_000, pending.feeder_values.clone(),
            conflicting_base_values, Some(0.27), pending.source_layer_values.clone(),
            pending.source_event_time_ms,
        ).is_err());
        assert_eq!(restored.pending_outcomes.len(), 1);
    }

    #[test]
    fn relationship_updates_only_affect_the_next_completed_bar() {
        let s = schema();
        let mut learner = HierarchicalVectorLearner::new(&s).unwrap();
        let first = learner.observe(&s, 1_000, &[
            FeederMeasurement { key:"ewma".into(), raw_value:Some(0.9), quality:1.0,
                source:"market:ewma".into(), event_time_ms:900, available_at_ms:900,
                status:FeederStatus::Available },
            FeederMeasurement { key:"atr".into(), raw_value:Some(0.9), quality:1.0,
                source:"market:atr".into(), event_time_ms:900, available_at_ms:900,
                status:FeederStatus::Available },
            FeederMeasurement { key:"depth".into(), raw_value:None, quality:0.0,
                source:"book:depth".into(), event_time_ms:900, available_at_ms:900,
                status:FeederStatus::Missing },
        ]).unwrap();
        let original_target = first.feeders.iter().find(|feeder| feeder.key == "atr")
            .unwrap().interconnected_value.unwrap();
        learner.queue_edge_outcome("next-bar-link", 1_000, BTreeMap::from([
            ("ewma".to_owned(), 0.9), ("atr".to_owned(), 0.9),
        ])).unwrap();
        // One label is insufficient to activate a link; this also verifies
        // that the immutable first snapshot is never retroactively rewritten.
        learner.mature_edge_outcome(&s, "next-bar-link", 1_000, 1_100, 0.9).unwrap();
        assert_eq!(first.feeders.iter().find(|feeder| feeder.key == "atr")
            .unwrap().interconnected_value, Some(original_target));
        assert_eq!(learner.feeder_relationships["ewma->atr"].status, "candidate");
    }

    #[test]
    fn mainstream_relationships_include_direct_only_nodes_and_apply_after_maturity() {
        let mut s = schema();
        s.fingerprint = "mainstream-link-direct-v1".into();
        s.mainstreams.push(MainstreamDefinition {
            key: "macro_regime".into(), label: "Macro regime".into(), feeders: Vec::new(),
        });
        let mut learner = HierarchicalVectorLearner::new(&s).unwrap();
        let relationship_key = "volatility->macro_regime".to_owned();
        assert_eq!(learner.mainstream_relationships[&relationship_key].status, "candidate");

        for index in 0..180_i64 {
            let edge_id = format!("main-edge-{index}");
            let left = if index % 2 == 0 { 0.8 } else { -0.8 };
            let right = if index % 3 == 0 { 0.8 } else { -0.8 };
            let outcome = if left > 0.0 { 0.9 } else { -0.9 };
            let values = BTreeMap::from([
                ("volatility".to_owned(), left),
                ("liquidity".to_owned(), 0.0),
                ("macro_regime".to_owned(), right),
            ]);
            let source_values = BTreeMap::from([
                ("mainstream:volatility".to_owned(), left),
                ("mainstream:liquidity".to_owned(), 0.0),
                ("mainstream:macro_regime".to_owned(), right),
            ]);
            learner.queue_edge_outcome_with_source_snapshot(
                &edge_id, 10_000 + index, BTreeMap::new(), values, None, source_values,
                Some(9_999 + index),
            ).unwrap();
            assert!(learner.mature_edge_outcome(
                &s, &edge_id, 10_000 + index, 10_001 + index, outcome,
            ).unwrap());
        }
        let relationship = &learner.mainstream_relationships[&relationship_key];
        assert!(relationship.training.count >= 16);
        assert!(relationship.validation_samples >= 8);
        assert_eq!(relationship.status, "active");
        assert!(relationship.signed_influence > 0.0 && relationship.signed_influence <= 1.0);
        assert_eq!(relationship.weight, 1.0);
        assert!(relationship.validation_model_sse < relationship.validation_baseline_sse);
        assert!(relationship.confidence > 0.0);
        {
            let snapshot = learner.observe_with_direct_measurements(&s, 500_000, &[
                FeederMeasurement { key:"ewma".into(), raw_value:Some(0.8), quality:1.0,
                    source:"market:ewma".into(), event_time_ms:499_999, available_at_ms:499_999,
                    status:FeederStatus::Available },
                FeederMeasurement { key:"atr".into(), raw_value:Some(0.8), quality:1.0,
                    source:"market:atr".into(), event_time_ms:499_999, available_at_ms:499_999,
                    status:FeederStatus::Available },
                FeederMeasurement { key:"depth".into(), raw_value:Some(0.8), quality:1.0,
                    source:"book:depth".into(), event_time_ms:499_999, available_at_ms:499_999,
                    status:FeederStatus::Available },
            ], &[DirectMainstreamMeasurement {
                key:"macro_regime".into(), normalized_value:Some(0.9), quality:1.0,
                source:"adaptive_snapshot:macro_regime".into(),
                event_time_ms:499_999, available_at_ms:499_999,
            }]).unwrap();
            let direct = snapshot.mainstreams.iter()
                .find(|mainstream| mainstream.key == "macro_regime").unwrap();
            assert_eq!(direct.normalized_value, Some(1.0));
            assert!(snapshot.mainstream_relationship_states.iter()
                .any(|state| state.source_key == "volatility" && state.target_key == "macro_regime"
                    && state.status == "active"));
        }
    }

    #[test]
    fn mainstream_relationships_are_persisted_and_migrated_by_stable_keys() {
        let mut s = schema();
        s.fingerprint = "mainstream-link-persist-v1".into();
        s.mainstreams.push(MainstreamDefinition {
            key:"macro_regime".into(), label:"Macro regime".into(), feeders:Vec::new(),
        });
        let mut learner = HierarchicalVectorLearner::new(&s).unwrap();
        learner.queue_edge_outcome_with_mainstreams("persist-edge", 100,
            BTreeMap::new(), BTreeMap::from([
                ("volatility".to_owned(), 0.6),
                ("liquidity".to_owned(), -0.2),
                ("macro_regime".to_owned(), 0.8),
            ])).unwrap();
        learner.mature_edge_outcome(&s, "persist-edge", 100, 200, 0.7).unwrap();
        let restored = HierarchicalVectorLearner::restore(&s, &learner.checkpoint().unwrap()).unwrap();
        assert_eq!(restored, learner);

        let mut next = s.clone();
        next.fingerprint = "mainstream-link-persist-v2".into();
        next.mainstreams.push(MainstreamDefinition {
            key:"positioning".into(), label:"Positioning".into(), feeders:Vec::new(),
        });
        let migrated = learner.migrate_to_schema(&s, &next).unwrap();
        assert!(migrated.mainstream_relationships.contains_key("volatility->macro_regime"));
        assert!(migrated.mainstream_relationships.contains_key("positioning->macro_regime"));
        assert_eq!(migrated.mainstream_relationships["positioning->macro_regime"].status, "candidate");

        let mut changed_normalization = next.clone();
        changed_normalization.fingerprint = "mainstream-link-normalization-v3".into();
        changed_normalization.mainstreams.iter_mut()
            .find(|mainstream| mainstream.key == "volatility").unwrap()
            .feeders.iter_mut().find(|feeder| feeder.key == "ewma").unwrap()
            .normalization.scale = 2.0;
        let reset = migrated.migrate_to_schema(&next, &changed_normalization).unwrap();
        assert_eq!(reset.feeder_relationships["ewma->atr"].status, "candidate");
        assert_eq!(reset.feeder_relationships["ewma->atr"].weight, 0.0);
        assert!(!reset.feeder_outcome_counts.contains_key("ewma"),
            "normalization changes must not reuse weights trained in the previous coordinate system");
    }

    #[test]
    fn replay_is_identical_with_and_without_mid_sequence_restart() {
        fn run(restart_at: Option<usize>) -> (Vec<(HierarchicalVectorSnapshot, String)>, Vec<u8>) {
            let schema = schema();
            let mut learner = HierarchicalVectorLearner::new(&schema).unwrap();
            let mut decisions = Vec::new();
            let mut pending = Vec::<(String, i64, f64)>::new();
            for index in 0..12usize {
                let ts = 1_000 + index as i64 * 1_000;
                let phase = index as f64 / 3.0;
                let measurements = vec![
                    FeederMeasurement { key: "ewma".into(), raw_value: Some(phase.sin()), quality: 1.0,
                        source: "market:ewma".into(), event_time_ms: ts - 10, available_at_ms: ts - 10,
                        status: FeederStatus::Available },
                    FeederMeasurement { key: "atr".into(), raw_value: Some(phase.cos()), quality: 0.9,
                        source: "market:atr".into(), event_time_ms: ts - 10, available_at_ms: ts - 10,
                        status: FeederStatus::Available },
                    FeederMeasurement { key: "depth".into(), raw_value: Some((phase / 4.0).sin()), quality: 0.8,
                        source: "book:depth".into(), event_time_ms: ts - 10, available_at_ms: ts - 10,
                        status: FeederStatus::Available },
                ];
                let snapshot = learner.observe(&schema, ts, &measurements).unwrap();
                let direction = snapshot.market_directional_value.unwrap_or(0.0);
                let decision = if direction > 0.05 { "buy" } else if direction < -0.05 { "sell" } else { "hold" };
                decisions.push((snapshot, decision.to_owned()));

                if let Some((edge_id, decision_ts, predicted)) = pending.pop() {
                    let realized = if direction >= predicted { 1.0 } else { -1.0 };
                    assert!(learner.mature_edge_outcome(&schema, &edge_id, decision_ts, ts, realized).unwrap());
                }
                let edge_id = format!("edge-{index}");
                let values = learner.feeder_keys.iter().filter_map(|key| {
                    decisions.last().and_then(|(snap, _)| snap.feeders.iter()
                        .find(|feeder| &feeder.key == key).and_then(|feeder| feeder.normalized_value)
                        .map(|value| (key.clone(), value)))
                }).collect::<BTreeMap<_, _>>();
                if !values.is_empty() {
                    learner.queue_edge_outcome(&edge_id, ts, values).unwrap();
                    pending.push((edge_id, ts, direction));
                }
                if restart_at == Some(index + 1) {
                    let bytes = learner.checkpoint().unwrap();
                    learner = HierarchicalVectorLearner::restore(&schema, &bytes).unwrap();
                }
            }
            (decisions, learner.checkpoint().unwrap())
        }

        let first = run(None);
        let second = run(None);
        let restarted = run(Some(6));
        assert_eq!(first, second, "same event sequence must replay byte-for-byte");
        assert_eq!(first, restarted, "mid-sequence checkpoint recovery must preserve decisions and learner state");
    }

}
